//! Shared stance inverse dynamics for revolute actuators. The world-frame
//! linear Jacobian has metres per radian and the force is in newtons. This
//! computes the torque readout *after* a solve, never its feasibility.

use std::collections::BTreeSet;

use frob_core::evidence::DetClass;
use frob_core::id::Blake3;
use frob_core::qty::{Force, QuantityAlias, Torque};
use frob_core::refusal::Refusal;

use crate::ir::{Dim, Program, ProgramBuilder, Ty};

/// Emit one joint row. Every body uses the same program for a given number
/// of supports. Adding the actuator bound to each contact separately would
/// clip cancelling loads and violate virtual work.
#[allow(clippy::result_large_err)]
pub fn stance_program(contacts: usize) -> Result<Program, Refusal> {
    program(contacts, Ty::F32)
}

/// Native double-precision readout from the kitchen controller's QP.
/// It solves for *fractions* of the robot's weight, so the force scale
/// must be applied exactly once. Preserve the solver's multiplication
/// order (J times fraction, then newtons) for closed-loop replay.
#[allow(clippy::result_large_err)]
pub fn solver_stance_program(contacts: usize) -> Result<Program, Refusal> {
    program(contacts, Ty::F64)
}

#[allow(clippy::result_large_err)]
fn program(contacts: usize, ty: Ty) -> Result<Program, Refusal> {
    let solver = ty == Ty::F64;
    let prefix = if solver { "K-stance-qp" } else { "K-stance" };
    let mut b = ProgramBuilder::new(
        format!("{prefix}-{contacts}"),
        "frob_kir::stance::torque_reference",
        DetClass::D2PerBackend,
    );
    let torque = Dim(Torque::DIMENSION);
    let mut tau = b.input("inertial_nm", ty, torque)?;
    let effort = b.input("effort_nm", ty, torque)?;
    let force = Dim(Force::DIMENSION);
    let scale = if solver {
        Some(b.input("force_unit_n", ty, force)?)
    } else {
        None
    };
    for i in 0..contacts {
        for axis in ["x", "y", "z"] {
            let j = b.input(format!("j_world_{i}_{axis}"), ty, Dim::LENGTH)?;
            let load = if let Some(scale) = scale {
                let f = b.input(format!("fraction_world_{i}_{axis}"), ty, Dim::DIMENSIONLESS)?;
                let fraction = b.mul(j, f, "J * fraction")?;
                b.mul(fraction, scale, "J * fraction * force_unit_n")?
            } else {
                let f = b.input(format!("force_world_{i}_{axis}"), ty, force)?;
                b.mul(j, f, "J * force")?
            };
            tau = b.sub(tau, load, "tau - J * force")?;
        }
    }
    let lower = b.neg(effort, "-effort")?;
    let above = b.max(tau, lower, "lower bound")?;
    let bounded = b.min(above, effort, "upper bound")?;
    b.output("unclamped_nm", ty, torque, tau);
    b.output("command_nm", ty, torque, bounded);
    b.build()
}

/// Independent double-precision reference for one joint. Each input pair
/// contains a Jacobian column followed by the contact force in world xyz.
pub fn torque_reference(inertial: f64, effort: f64, loads: &[([f64; 3], [f64; 3])]) -> (f64, f64) {
    let load = loads
        .iter()
        .map(|(j, f)| j[0] * f[0] + j[1] * f[1] + j[2] * f[2])
        .sum::<f64>();
    let tau = inertial - load;
    (tau, tau.clamp(-effort, effort))
}

/// Orders must come from the current controller. Equal counts alone cannot
/// distinguish left support from right support or an actuator reorder.
#[derive(Clone, Debug, PartialEq)]
pub struct Layout {
    pub model: Blake3,
    pub admitted_context: Option<Blake3>,
    pub contacts: Vec<usize>,
    pub actuators: Vec<usize>,
    pub effort_nm: Vec<f32>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Fallback {
    UnknownContext,
    ActiveSet,
    ActuatorLayout,
    InvalidData,
}

pub struct StanceKernel {
    program: Program,
    layout: Layout,
}

impl StanceKernel {
    #[allow(clippy::result_large_err)]
    pub fn new(layout: Layout) -> Result<Self, Refusal> {
        Ok(Self {
            program: stance_program(layout.contacts.len())?,
            layout,
        })
    }

    pub fn program(&self) -> &Program {
        &self.program
    }

    /// Reference execution through the same typed IR consumed by emit_rust
    /// and emit_dialect. Jacobian storage is contact-major then actuator-major.
    /// Return a complete command vector or call the full controller this tick.
    pub fn evaluate_or_full(
        &self,
        live: &Layout,
        inertial_nm: &[f32],
        columns_m: &[[f32; 3]],
        forces_n: &[[f32; 3]],
        full: impl FnOnce(Fallback) -> Vec<f32>,
    ) -> Vec<f32> {
        if live.admitted_context.is_none()
            || live.admitted_context != self.layout.admitted_context
            || live.model != self.layout.model
        {
            return full(Fallback::UnknownContext);
        }
        let unique = |v: &[usize]| v.iter().collect::<BTreeSet<_>>().len() == v.len();
        if live.contacts.is_empty()
            || live.contacts != self.layout.contacts
            || !unique(&live.contacts)
        {
            return full(Fallback::ActiveSet);
        }
        let n = live.actuators.len();
        if n == 0
            || live.actuators != self.layout.actuators
            || !unique(&live.actuators)
            || live.effort_nm != self.layout.effort_nm
            || live.effort_nm.len() != n
            || live.effort_nm.iter().any(|&x| !x.is_finite() || x <= 0.)
        {
            return full(Fallback::ActuatorLayout);
        }
        if inertial_nm.len() != n
            || forces_n.len() != live.contacts.len()
            || n.checked_mul(forces_n.len()) != Some(columns_m.len())
            || inertial_nm
                .iter()
                .chain(columns_m.iter().flatten())
                .chain(forces_n.iter().flatten())
                .any(|v| !v.is_finite())
        {
            return full(Fallback::InvalidData);
        }
        let mut commands = Vec::with_capacity(n);
        let mut args = Vec::with_capacity(self.program.inputs.len());
        for (d, &inertial) in inertial_nm.iter().enumerate() {
            args.clear();
            args.extend([inertial, live.effort_nm[d]]);
            for (k, f) in forces_n.iter().enumerate() {
                let j = columns_m[k * n + d];
                for axis in 0..3 {
                    args.extend([j[axis], f[axis]]);
                }
            }
            let Ok(pair) = self.program.eval_f32(&args) else {
                return full(Fallback::InvalidData);
            };
            if !pair[0].is_finite() || !pair[1].is_finite() {
                return full(Fallback::InvalidData);
            }
            commands.push(pair[1]);
        }
        commands
    }
}
