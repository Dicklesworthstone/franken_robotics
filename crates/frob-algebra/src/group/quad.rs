//! Shared discovery for the planar flat-velocity task. Four foot drives
//! each have pitch and roll shafts. The planar task has its own geometry
//! and model ID, distinct from a twelve-joint articulated pose model.
//! Analysis and policy construction must agree on these tensor positions.

use super::{
    AlgebraError, FiniteGroup,
    context::{
        Anchor, BodyLayout, Channel, Direction, Joint, MechGroup, Module, ObsGroup, Observation,
        Placement,
    },
};
use frob_core::{id::hash_blob, m1_contracts::ModelId};

/// Horizontal mount of the planar range sensor, in micrometres.
pub const FRONT_UM: i64 = 326_000;
/// Lateral position of the 500 g load, in micrometres.
pub const PAYLOAD_Y_UM: i64 = 60_000;
/// Point mass of the one-sided load, in grams.
pub const PAYLOAD_G: i64 = 500;

/// The three calibrated designs used by the planar velocity experiments.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Cohort {
    /// Forward-only range, bilateral policy action.
    #[default]
    FrontLidar,
    /// Centred omnidirectional range and both command directions.
    Symmetric,
    /// Forward range and a fixed offset mass on the left.
    PayloadLeft,
}

impl Cohort {
    /// Canonical design name within this task.
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::FrontLidar => "velocity-quad-front-lidar",
            Self::Symmetric => "velocity-quad-sym",
            Self::PayloadLeft => "velocity-quad-loaded",
        }
    }

    /// Resolve only the supported planar designs and registered aliases.
    #[must_use]
    pub fn named(name: &str) -> Option<Self> {
        match name {
            "velocity-quad-front-lidar" => Some(Self::FrontLidar),
            "velocity-quad-sym" | "quad-a" => Some(Self::Symmetric),
            "velocity-quad-loaded" | "@fixture:trivial-gamma-obs" => Some(Self::PayloadLeft),
            _ => None,
        }
    }

    /// Canonical role names in observation tensor order.
    #[must_use]
    pub const fn observation_names(self) -> [&'static str; 15] {
        [
            "command.vx",
            "command.vy",
            "command.yaw_rate",
            "body.vx",
            "body.vy",
            "body.yaw_rate",
            "gravity.x",
            "gravity.y",
            "traction.left",
            "traction.right",
            "leg[0].stance",
            "leg[1].stance",
            "leg[2].stance",
            "leg[3].stance",
            match self {
                Self::Symmetric => "range.center",
                Self::FrontLidar | Self::PayloadLeft => "range.front",
            },
        ]
    }

    /// Canonical role names in action tensor order.
    #[must_use]
    pub const fn action_names(self) -> [&'static str; 8] {
        [
            "leg[0].pitch",
            "leg[0].roll",
            "leg[1].pitch",
            "leg[1].roll",
            "leg[2].pitch",
            "leg[2].roll",
            "leg[3].pitch",
            "leg[3].roll",
        ]
    }
}

/// Discover module images and signed motor actions before sensing.
pub fn mechanical() -> Result<MechGroup, AlgebraError> {
    let sites = [(1, 1), (1, -1), (-1, 1), (-1, -1)]
        .map(|(x, y)| Module {
            at: Anchor::Grid([x * 260_000, y * 190_000, 0]),
            card: hash_blob(b"planar drive"),
            joints: [1, 0]
                .map(|axis| Joint {
                    axis: Direction { axis, sign: 1 },
                    limits: [-640_000, 640_000],
                    gear: 1,
                    motor_direction: 1,
                    actuator_card: hash_blob(b"foot speed"),
                })
                .to_vec(),
        })
        .to_vec();
    BodyLayout {
        model: ModelId::from_canonical_bytes(b"frob/planar-quad-velocity/1"),
        candidates: FiniteGroup::D2,
        chassis_moments: [12, 32, 44],
        sites,
    }
    .discover()
}

fn sensor(x: i64, y: i64, kind: &[u8]) -> Placement {
    Placement {
        at: Anchor::Grid([x, y, 0]),
        facing: None,
        card: hash_blob(kind),
    }
}

/// Restrict the mechanical action to the actual observation and actuator
/// tuples. Call `channels(g)` on the returned group for both signed maps.
/// The live distribution and task law must still be admitted separately.
pub fn observations(cohort: Cohort) -> Result<ObsGroup, AlgebraError> {
    let group = mechanical()?;
    let model = group.layout().model.clone();
    let range = if cohort == Cohort::Symmetric {
        sensor(0, 0, b"centered planar range")
    } else {
        Placement {
            facing: Some(Direction { axis: 0, sign: 1 }),
            ..sensor(FRONT_UM, 0, b"front range")
        }
    };
    let calibration = vec![
        sensor(0, 0, b"command"),
        sensor(0, 190_000, b"traction"),
        sensor(0, -190_000, b"traction"),
        sensor(0, 0, b"tilt"),
        range,
    ];
    use Channel::{Axial, Contact, MeasuredAxial, MeasuredPolar, Polar, Reading};
    let sensors = vec![
        MeasuredPolar(0, 0),
        MeasuredPolar(0, 1),
        MeasuredAxial(0, 2),
        Polar(0),
        Polar(1),
        Axial(2),
        MeasuredPolar(3, 0),
        MeasuredPolar(3, 1),
        Reading(1),
        Reading(2),
        Contact(0),
        Contact(1),
        Contact(2),
        Contact(3),
        Reading(4),
    ];
    let payload = if cohort == Cohort::PayloadLeft {
        vec![sensor(0, PAYLOAD_Y_UM, &PAYLOAD_G.to_le_bytes())]
    } else {
        vec![]
    };
    group.observe(Observation {
        model,
        sensors,
        actuators: (0..8).collect(),
        calibration: Some(calibration),
        soles: Some(vec![hash_blob(b"rubber"); 4]),
        payload: Some(payload),
        task: Some(vec![]),
    })
}

#[cfg(test)]
mod tests {
    use super::super::context::Breaker;
    use super::*;

    #[test]
    fn report_and_controller_use_identical_quad_channels() {
        assert_eq!(Cohort::named("unknown"), None);
        assert_eq!(Cohort::named("quad-sym"), None);
        assert_eq!(Cohort::named("quad-a"), Some(Cohort::Symmetric));
        assert_eq!(mechanical().unwrap().elements().elements(), [0, 1, 2, 3]);
        for cohort in [Cohort::Symmetric, Cohort::FrontLidar, Cohort::PayloadLeft] {
            assert_eq!(Cohort::named(cohort.name()), Some(cohort));
            let group = observations(cohort).unwrap();
            assert_eq!(group.mechanical(), &mechanical().unwrap());
            assert_eq!(group.key().sensors.len(), cohort.observation_names().len());
            assert_eq!(group.key().actuators.len(), cohort.action_names().len());
            for &g in group.mechanical().elements().elements() {
                let expected = match cohort {
                    Cohort::PayloadLeft if g == 1 => Some(Breaker::Payload),
                    Cohort::FrontLidar | Cohort::PayloadLeft if g == 2 || g == 3 => {
                        Some(Breaker::Calibration)
                    }
                    _ => None,
                };
                assert_eq!(group.channels(g).is_ok(), expected.is_none());
                // Calibration is checked first if both it and the payload move.
                assert_eq!(group.breaker(g), expected);
            }
        }
    }
}
