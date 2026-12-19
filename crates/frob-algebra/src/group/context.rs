//! Compile a discovered bilateral generator into ordered observations and commands.
//! The cached permutations are private. A change of context takes effect before
//! either side of a policy tick is transformed.

use std::collections::BTreeMap;

use frob_core::id::Blake3;
use frob_core::m1_contracts::{ModelId, SignedPermutation};

use super::{AlgebraError, SignedPermOp};

mod action;
mod discover;

pub use action::{
    ActionReport, ActionTick, CompiledActions, LiveContext, ObsGroup, Observation, Support,
};
pub use discover::{
    Anchor, BodyLayout, Direction, Frame, Joint, MechGroup, Module, Placement, Subgroup,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Channel {
    Position(usize),
    Velocity(usize),
    /// Component of a polar vector at a fixed sensor origin, e.g. acceleration.
    Polar(usize),
    /// Component of an axial vector at a fixed sensor origin, e.g. angular velocity.
    Axial(usize),
    /// Scalar on a physical contact site.
    Contact(usize),
    /// Scalar from a mounted sensor in calibration order.
    Reading(usize),
    /// Component in the calibrated axes at a mounted sensor.
    MeasuredPolar(usize, usize),
    MeasuredAxial(usize, usize),
}

/// An acquired stabilizer for one part of the context. None means unknown.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Constraint {
    pub digest: Blake3,
    pub retains_mirror: Option<bool>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Context {
    pub model: ModelId,
    pub sensors: Vec<Channel>,
    /// Joint index for each actuator slot in command order.
    pub actuators: Vec<usize>,
    pub calibration: Constraint,
    pub soles: Constraint,
    pub payload: Constraint,
    pub task: Constraint,
    pub terrain: Constraint,
    pub contacts: Constraint,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Breaker {
    UnknownContext,
    Model,
    SensorOrder,
    ActuatorOrder,
    Calibration,
    Soles,
    Payload,
    Task,
    Terrain,
    Contacts,
    Gravity,
    Geometry,
    JointAxis,
    Transmission,
    JointLimits,
    Stale,
}

/// Mechanical action and sensor-frame reflection supplied by discovery.
/// No joint name or channel position is interpreted as a symmetry.
#[derive(Debug, Clone)]
pub struct BilateralGenerator {
    pub model: ModelId,
    pub joints: SignedPermutation,
    pub axes: SignedPermutation,
}

#[derive(Debug, Clone)]
pub struct CompiledMirror {
    context: Context,
    observations: SignedPermOp,
    commands: SignedPermOp,
}

#[derive(Debug, Clone, PartialEq)]
pub struct PolicyTick {
    /// Observations actually delivered to the policy.
    pub observations: Vec<f64>,
    /// Commands in the original robot's actuator order.
    pub commands: Vec<f64>,
    /// A broken or stale constraint reduces this C2 action to the identity.
    pub lost_mirror: Option<Breaker>,
}

fn invalid(message: &str) -> AlgebraError {
    AlgebraError::InvalidRepresentation(message.into())
}

fn involution(p: &SignedPermutation) -> Result<(), AlgebraError> {
    p.validate()
        .map_err(|_| invalid("invalid signed permutation"))?;
    for (source, &target) in p.target_index.iter().enumerate() {
        if p.target_index[target] != source || p.signs[target] != p.signs[source] {
            return Err(invalid("bilateral generator must square to identity"));
        }
    }
    Ok(())
}

fn compile_order<T: Ord + Copy>(
    slots: &[T],
    image: impl Fn(T) -> Result<(T, i8), AlgebraError>,
) -> Result<SignedPermOp, AlgebraError> {
    let index: BTreeMap<_, _> = slots
        .iter()
        .copied()
        .enumerate()
        .map(|(i, x)| (x, i))
        .collect();
    if index.is_empty() || index.len() != slots.len() {
        return Err(invalid("empty or repeated channel"));
    }
    let mut perm = Vec::with_capacity(slots.len());
    let mut signs = Vec::with_capacity(slots.len());
    for &source in slots {
        let (target, sign) = image(source)?;
        perm.push(
            *index
                .get(&target)
                .ok_or_else(|| invalid("missing mirror channel"))?,
        );
        signs.push(sign);
    }
    SignedPermOp::new(perm, signs)
}

fn transform(op: &SignedPermOp, values: &[f64]) -> Result<Vec<f64>, AlgebraError> {
    if values.len() != op.perm.len() {
        return Err(AlgebraError::DimensionMismatch {
            expected: op.perm.len(),
            observed: values.len(),
        });
    }
    let mut mapped = vec![0.; values.len()];
    for (i, &target) in op.perm.iter().enumerate() {
        mapped[target] = values[i] * f64::from(op.signs[i]);
    }
    Ok(mapped)
}

impl BilateralGenerator {
    pub fn compile(&self, context: Context) -> Result<CompiledMirror, AlgebraError> {
        if self.model != context.model || self.axes.target_index.len() != 3 {
            return Err(invalid("generator/model mismatch or missing 3D frame"));
        }
        involution(&self.joints)?;
        involution(&self.axes)?;
        let axes = &self.axes.target_index;
        let mut det = self.axes.signs.iter().product::<i8>();
        for (i, a) in axes.iter().enumerate() {
            for b in &axes[..i] {
                if a < b {
                    det = -det;
                }
            }
        }
        if det != -1 {
            return Err(invalid("expected an orientation-reversing frame action"));
        }
        let joint = |j: usize| {
            let target = self
                .joints
                .target_index
                .get(j)
                .ok_or_else(|| invalid("unknown joint index"))?;
            Ok((*target, self.joints.signs[j]))
        };
        let observations = compile_order(&context.sensors, |channel| {
            use Channel::{Axial, Polar, Position, Velocity};
            Ok(match channel {
                Position(i) => {
                    let (j, sign) = joint(i)?;
                    (Position(j), sign)
                }
                Velocity(i) => {
                    let (j, sign) = joint(i)?;
                    (Velocity(j), sign)
                }
                Polar(i) | Axial(i) => {
                    let &j = axes.get(i).ok_or_else(|| invalid("unknown sensor axis"))?;
                    let sign = self.axes.signs[i];
                    if matches!(channel, Axial(_)) {
                        (Axial(j), det * sign)
                    } else {
                        (Polar(j), sign)
                    }
                }
                Channel::Contact(_)
                | Channel::Reading(_)
                | Channel::MeasuredPolar(..)
                | Channel::MeasuredAxial(..) => {
                    return Err(invalid(
                        "mount or contact channels require a discovered layout",
                    ));
                }
            })
        })?;
        // The dual of an orthogonal joint action is the same signed permutation.
        let commands = compile_order(&context.actuators, joint)?;
        Ok(CompiledMirror {
            context,
            observations,
            commands,
        })
    }
}

impl CompiledMirror {
    /// Intersect the mechanical C2 with every acquired stabilizer. Re-check the
    /// entire key on every tick, even when a new digest also claims symmetry.
    pub fn breaker(&self, current: Option<&Context>) -> Option<Breaker> {
        let Some(now) = current else {
            return Some(Breaker::UnknownContext);
        };
        let key = &self.context;
        if now.model != key.model {
            return Some(Breaker::Model);
        }
        if now.sensors != key.sensors {
            return Some(Breaker::SensorOrder);
        }
        if now.actuators != key.actuators {
            return Some(Breaker::ActuatorOrder);
        }
        for (reason, cached, live) in [
            (Breaker::Calibration, key.calibration, now.calibration),
            (Breaker::Soles, key.soles, now.soles),
            (Breaker::Payload, key.payload, now.payload),
            (Breaker::Task, key.task, now.task),
            (Breaker::Terrain, key.terrain, now.terrain),
            (Breaker::Contacts, key.contacts, now.contacts),
        ] {
            if cached != live || live.retains_mirror != Some(true) {
                return Some(reason);
            }
        }
        None
    }

    /// Evaluate rho_act^-1 policy(rho_obs x), falling back to unmodified
    /// input and output on this very tick if the action is no longer valid.
    pub fn tick(
        &self,
        current: Option<&Context>,
        values: &[f64],
        policy: impl FnOnce(&[f64]) -> Vec<f64>,
    ) -> Result<PolicyTick, AlgebraError> {
        let lost_mirror = self.breaker(current);
        let layout = current.unwrap_or(&self.context);
        if values.len() != layout.sensors.len() || values.iter().any(|v| !v.is_finite()) {
            return Err(invalid("incomplete or nonfinite observation"));
        }
        let observations = if lost_mirror.is_some() {
            values.to_vec()
        } else {
            transform(&self.observations, values)?
        };
        let mut commands = policy(&observations);
        if commands.len() != layout.actuators.len() || commands.iter().any(|v| !v.is_finite()) {
            return Err(invalid("incomplete or nonfinite command"));
        }
        if lost_mirror.is_none() {
            // The inverse is the generator itself for this checked C2 action.
            commands = transform(&self.commands, &commands)?;
        }
        Ok(PolicyTick {
            observations,
            commands,
            lost_mirror,
        })
    }
}
