//! Induce ordered sensor and command maps, then intersect with a live
//! world. Static channel actions and permission to apply them are distinct.

use std::collections::BTreeMap;

use frob_core::id::Blake3;
use frob_core::m1_contracts::ModelId;

use super::discover::{Images, composes};
use super::{
    AlgebraError, Anchor, Breaker, Channel, Frame, MechGroup, Placement, SignedPermOp, Subgroup,
    compile_order, invalid, transform,
};

/// A missing acquisition differs from a known empty set. Task placements
/// include goals and guards. A term without a declared transform makes the
/// task unknown. Joint numbers are in site order, then local screw order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Observation {
    pub model: ModelId,
    pub sensors: Vec<Channel>,
    pub actuators: Vec<usize>,
    pub calibration: Option<Vec<Placement>>,
    pub soles: Option<Vec<Blake3>>,
    pub payload: Option<Vec<Placement>>,
    pub task: Option<Vec<Placement>>,
}

impl Observation {
    #[must_use]
    pub fn known(&self) -> bool {
        self.calibration.is_some()
            && self.soles.is_some()
            && self.payload.is_some()
            && self.task.is_some()
    }

    fn difference(&self, now: &Self) -> Option<Breaker> {
        [
            (self.model != now.model, Breaker::Model),
            (self.sensors != now.sensors, Breaker::SensorOrder),
            (self.actuators != now.actuators, Breaker::ActuatorOrder),
            (self.calibration != now.calibration, Breaker::Calibration),
            (self.soles != now.soles, Breaker::Soles),
            (self.payload != now.payload, Breaker::Payload),
            (self.task != now.task, Breaker::Task),
        ]
        .into_iter()
        .find_map(|(changed, reason)| changed.then_some(reason))
    }
}

/// A fixed first-swing convention is part of the state, even when two
/// legs currently have the same normal load.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Support {
    pub loaded: bool,
    pub slipping: bool,
    pub phase: u32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LiveContext {
    pub observation: Observation,
    /// Exact direction in body coordinates, in a common fixed-point unit.
    pub gravity: Option<[i64; 3]>,
    pub terrain: Option<Vec<Placement>>,
    pub contacts: Option<Vec<Support>>,
}

impl LiveContext {
    fn difference(&self, now: &Self) -> Option<Breaker> {
        self.observation
            .difference(&now.observation)
            .or_else(|| (self.gravity != now.gravity).then_some(Breaker::Gravity))
            .or_else(|| (self.terrain != now.terrain).then_some(Breaker::Terrain))
            .or_else(|| (self.contacts != now.contacts).then_some(Breaker::Contacts))
    }
}

impl Frame {
    fn permutation(self, placements: &[Placement]) -> Option<Vec<usize>> {
        let index: BTreeMap<_, _> = placements
            .iter()
            .copied()
            .enumerate()
            .map(|(i, x)| (x, i))
            .collect();
        if index.len() != placements.len() {
            return None;
        }
        placements
            .iter()
            .map(|item| index.get(&self.placement(item)?).copied())
            .collect()
    }

    /// The full placed set has to be invariant. A grid cell is identified
    /// by both its coordinate and its material/height card.
    #[must_use]
    pub fn fixes(self, placements: &[Placement]) -> bool {
        self.permutation(placements).is_some()
    }

    #[must_use]
    pub fn fixes_direction(self, vector: [i64; 3]) -> bool {
        let anchor = Anchor::Grid(vector);
        self.anchor(anchor) == Some(anchor)
    }

    /// Exact signed image of a polar or axial vector, in the caller's
    /// fixed-point units. Non-grid images and overflow fail closed.
    #[must_use]
    pub fn grid_vector(self, vector: [i64; 3], axial: bool) -> Option<[i64; 3]> {
        let Anchor::Grid([x, y, z]) = self.anchor(Anchor::Grid(vector))? else {
            return None;
        };
        if axial && self.determinant() < 0 {
            Some([x.checked_neg()?, y.checked_neg()?, z.checked_neg()?])
        } else {
            Some([x, y, z])
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Action {
    observations: SignedPermOp,
    commands: SignedPermOp,
}

fn induce(g: usize, frame: Frame, images: &Images, key: &Observation) -> Result<Action, Breaker> {
    let slots = key.calibration.as_deref().unwrap_or_default();
    let mounted = frame.permutation(slots).ok_or(Breaker::Calibration)?;
    if g != 0 {
        if key.calibration.is_none() {
            return Err(Breaker::Calibration);
        }
        let soles = key.soles.as_deref().ok_or(Breaker::Soles)?;
        if images
            .sites
            .iter()
            .enumerate()
            .any(|(i, &j)| soles[i] != soles[j])
        {
            return Err(Breaker::Soles);
        }
        if !key
            .payload
            .as_deref()
            .is_some_and(|items| frame.fixes(items))
        {
            return Err(Breaker::Payload);
        }
        if !key.task.as_deref().is_some_and(|items| frame.fixes(items)) {
            return Err(Breaker::Task);
        }
    }
    let sensor = |i: usize| {
        // The tensor still exists when its mounting evidence goes missing.
        // Identity leaves slot indices untouched. No other element gets here.
        if g == 0 && key.calibration.is_none() {
            return Ok(i);
        }
        mounted
            .get(i)
            .copied()
            .ok_or_else(|| invalid("unknown sensor"))
    };
    let component = |i, radial, axial| {
        frame
            .axis(i, radial, axial)
            .ok_or_else(|| invalid("axis has no signed-permutation image"))
    };
    let observations = compile_order(&key.sensors, |ch| {
        use Channel::*;
        Ok(match ch {
            Position(i) | Velocity(i) => {
                let &j = images
                    .joints
                    .perm
                    .get(i)
                    .ok_or_else(|| invalid("unknown joint"))?;
                (
                    if matches!(ch, Position(_)) {
                        Position(j)
                    } else {
                        Velocity(j)
                    },
                    images.joints.signs[i],
                )
            }
            Polar(i) | Axial(i) => {
                let axial = matches!(ch, Axial(_));
                let (j, s) = component(i, false, axial)?;
                (if axial { Axial(j) } else { Polar(j) }, s)
            }
            Contact(i) => (
                Contact(
                    *images
                        .sites
                        .get(i)
                        .ok_or_else(|| invalid("unknown contact"))?,
                ),
                1,
            ),
            Reading(i) => (Reading(sensor(i)?), 1),
            MeasuredPolar(i, a) | MeasuredAxial(i, a) => {
                let j = sensor(i)?;
                let axial = matches!(ch, MeasuredAxial(..));
                let radial = slots.get(i).is_some_and(|p| p.at.radial());
                let (b, s) = component(a, radial, axial)?;
                (
                    if axial {
                        MeasuredAxial(j, b)
                    } else {
                        MeasuredPolar(j, b)
                    },
                    s,
                )
            }
        })
    })
    .map_err(|_| Breaker::SensorOrder)?;
    let commands = compile_order(&key.actuators, |i| {
        let &j = images
            .motors
            .perm
            .get(i)
            .ok_or_else(|| invalid("unknown motor"))?;
        Ok((j, images.motors.signs[i]))
    })
    .map_err(|_| Breaker::ActuatorOrder)?;
    Ok(Action {
        observations,
        commands,
    })
}

/// The observation-preserving subgroup. Constructed by filtering a
/// discovered mechanical action. Consumers can inspect only surviving maps.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ObsGroup {
    mechanical: MechGroup,
    key: Observation,
    elements: Subgroup,
    actions: Vec<Result<Action, Breaker>>,
}

impl MechGroup {
    pub fn observe(self, key: Observation) -> Result<ObsGroup, AlgebraError> {
        if key.model != self.layout.model {
            return Err(invalid("observation belongs to a different model"));
        }
        if key.actuators.len()
            != self
                .layout
                .sites
                .iter()
                .map(|s| s.joints.len())
                .sum::<usize>()
        {
            return Err(invalid("materialize every actuator exactly once"));
        }
        if key
            .soles
            .as_ref()
            .is_some_and(|v| v.len() != self.layout.sites.len())
        {
            return Err(invalid("incomplete sole evidence"));
        }
        if key.sensors.len() > 8192
            || key.actuators.len() > 2048
            || [&key.calibration, &key.payload, &key.task]
                .into_iter()
                .flatten()
                .any(|v| v.len() > 8192)
        {
            return Err(invalid("observation exceeds module layout budget"));
        }
        let actions: Vec<_> = self
            .images
            .iter()
            .enumerate()
            .map(|(g, result)| {
                let images = result.as_ref().map_err(|reason| *reason)?;
                let frame = Frame::new(self.elements.parent(), g).map_err(|_| Breaker::Geometry)?;
                induce(g, frame, images, &key)
            })
            .collect();
        let elements = self.elements.restrict(|g| actions[g].is_ok())?;
        for &g in elements.elements() {
            for &h in elements.elements() {
                let [a, b, c] = [g, h, elements.compose(g, h)?].map(|i| actions[i].as_ref().ok());
                let (Some(a), Some(b), Some(c)) = (a, b, c) else {
                    return Err(invalid("missing channel image"));
                };
                if !composes(&a.observations, &b.observations, &c.observations)
                    || !composes(&a.commands, &b.commands, &c.commands)
                {
                    return Err(invalid("inconsistent induced action"));
                }
            }
        }
        Ok(ObsGroup {
            mechanical: self,
            key,
            elements,
            actions,
        })
    }
}

impl ObsGroup {
    #[must_use]
    pub const fn elements(&self) -> &Subgroup {
        &self.elements
    }
    #[must_use]
    pub const fn mechanical(&self) -> &MechGroup {
        &self.mechanical
    }
    #[must_use]
    pub const fn key(&self) -> &Observation {
        &self.key
    }
    #[must_use]
    pub fn breaker(&self, g: usize) -> Option<Breaker> {
        self.actions
            .get(g)
            .map_or(Some(Breaker::Geometry), |x| x.as_ref().err().copied())
    }

    /// Sensor and actuator maps in tensor order.
    pub fn channels(&self, g: usize) -> Result<(&SignedPermOp, &SignedPermOp), AlgebraError> {
        self.actions
            .get(g)
            .and_then(|x| x.as_ref().ok())
            .map(|a| (&a.observations, &a.commands))
            .ok_or_else(|| invalid("element outside observation group"))
    }

    /// Site permutation and joint map in mechanical order.
    pub fn physical(&self, g: usize) -> Result<(&[usize], &SignedPermOp), AlgebraError> {
        self.channels(g)?;
        let images = self.mechanical.images[g]
            .as_ref()
            .map_err(|_| invalid("missing mechanical map"))?;
        Ok((&images.sites, &images.joints))
    }

    pub fn compile(self, key: LiveContext) -> Result<CompiledActions, AlgebraError> {
        if self.key != key.observation {
            return Err(invalid("stale observation key"));
        }
        if key
            .contacts
            .as_ref()
            .is_some_and(|v| v.len() != self.mechanical.layout.sites.len())
            || key.gravity == Some([0; 3])
            || key.terrain.as_ref().is_some_and(|v| v.len() > 8192)
        {
            return Err(invalid("invalid live context"));
        }
        let mut lost = Vec::new();
        for g in 0..self.actions.len() {
            if g == 0 {
                continue;
            }
            let frame = Frame::new(self.elements.parent(), g)?;
            let reason = if let Some(reason) = self.breaker(g) {
                Some(reason)
            } else if !key.gravity.is_some_and(|v| frame.fixes_direction(v)) {
                Some(Breaker::Gravity)
            } else if !key.terrain.as_deref().is_some_and(|v| frame.fixes(v)) {
                Some(Breaker::Terrain)
            } else {
                let (sites, _) = self.physical(g)?;
                (!key
                    .contacts
                    .as_ref()
                    .is_some_and(|v| sites.iter().enumerate().all(|(i, &j)| v[i] == v[j])))
                .then_some(Breaker::Contacts)
            };
            if let Some(reason) = reason {
                lost.push((g, reason));
            }
        }
        let retained = self
            .elements
            .restrict(|g| !lost.iter().any(|&(i, _)| g == i))?;
        let known = key.observation.known()
            && key.gravity.is_some()
            && key.terrain.is_some()
            && key.contacts.is_some();
        let report = ActionReport {
            mechanical: self.mechanical.elements.clone(),
            observed: self.elements.clone(),
            retained,
            lost,
            known,
        };
        Ok(CompiledActions {
            group: self,
            key,
            report,
            last_tick: None,
            invalidated: None,
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ActionReport {
    pub mechanical: Subgroup,
    pub observed: Subgroup,
    pub retained: Subgroup,
    pub lost: Vec<(usize, Breaker)>,
    pub known: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ActionTick {
    pub tick: u64,
    pub requested: usize,
    pub applied: usize,
    pub breaker: Option<Breaker>,
    pub observations: Vec<f64>,
    pub commands: Vec<f64>,
}

/// The cache is bound to the complete live context. Once invalidated it
/// never reactivates, even if a later key equals the old one.
#[derive(Debug)]
pub struct CompiledActions {
    group: ObsGroup,
    key: LiveContext,
    report: ActionReport,
    last_tick: Option<u64>,
    invalidated: Option<Breaker>,
}

impl CompiledActions {
    /// Snapshot at compilation. Each tick additionally reports any revocation.
    #[must_use]
    pub const fn report(&self) -> &ActionReport {
        &self.report
    }

    /// Evaluate rho_cmd(g^-1) policy(rho_obs(g) x). Use identity on a
    /// broken or stale action, including before the first policy call.
    pub fn tick(
        &mut self,
        tick: u64,
        requested: usize,
        live: Option<(u64, &LiveContext)>,
        values: &[f64],
        policy: impl FnOnce(&[f64]) -> Vec<f64>,
    ) -> Result<ActionTick, AlgebraError> {
        let stale = match live {
            None => Some(Breaker::UnknownContext),
            Some((stamp, _)) if stamp != tick || self.last_tick.is_some_and(|old| old >= tick) => {
                Some(Breaker::Stale)
            }
            Some((_, now)) => self.key.difference(now),
        };
        self.last_tick = Some(tick);
        self.invalidated = self.invalidated.or(stale);
        if requested >= self.group.actions.len() {
            return Err(invalid("unknown requested element"));
        }
        let breaker = self.invalidated.or_else(|| {
            self.report
                .lost
                .iter()
                .find(|&&(i, _)| i == requested)
                .map(|&(_, r)| r)
        });
        let applied = if breaker.is_some() { 0 } else { requested };
        let current = &live.map_or(&self.key, |(_, now)| now).observation;
        if values.len() != current.sensors.len() || values.iter().any(|v| !v.is_finite()) {
            return Err(invalid("incomplete or nonfinite observation"));
        }
        let observations = if applied == 0 {
            values.to_vec()
        } else {
            transform(self.group.channels(applied)?.0, values)?
        };
        let mut commands = policy(&observations);
        if commands.len() != current.actuators.len() || commands.iter().any(|v| !v.is_finite()) {
            return Err(invalid("incomplete or nonfinite command"));
        }
        if applied != 0 {
            let inverse = self.report.retained.inverse(applied)?;
            commands = transform(self.group.channels(inverse)?.1, &commands)?;
        }
        Ok(ActionTick {
            tick,
            requested,
            applied,
            breaker,
            observations,
            commands,
        })
    }
}
