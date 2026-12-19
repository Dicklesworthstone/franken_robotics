//! Three robots on one planar plant. The bilateral task has a forward
//! beam. The D2 design has an omnidirectional range reading at its origin
//! and commands from both ends. The payload case keeps the forward beam.

use frob_algebra::group::quad::{Cohort, PAYLOAD_G, PAYLOAD_Y_UM};

/// One point mass at the registered offset. Contact moment arms and
/// all physical sensor positions are measured about the updated COM.
#[derive(Debug, Clone, Copy)]
pub(super) struct Body {
    pub mass: f64,
    pub inertia: f64,
    pub com_y: f64,
}

impl Body {
    pub(super) fn for_cohort(cohort: Cohort, bare_mass: f64, bare_inertia: f64) -> Body {
        let load = if cohort == Cohort::PayloadLeft {
            PAYLOAD_G as f64 * 1e-3
        } else {
            0.
        };
        let y = PAYLOAD_Y_UM as f64 * 1e-6;
        let mass = bare_mass + load;
        let com_y = load * y / mass;
        Body {
            mass,
            inertia: bare_inertia + bare_mass * com_y.powi(2) + load * (y - com_y).powi(2),
            com_y,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use frob_algebra::group::{context::Breaker, quad::observations};

    #[test]
    fn asymmetric_sensor_and_payload_have_distinct_breakers_and_inertia() {
        assert_eq!((PAYLOAD_G, PAYLOAD_Y_UM), (500, 60_000));
        let full = observations(Cohort::Symmetric).unwrap();
        let lidar = observations(Cohort::FrontLidar).unwrap();
        let loaded = observations(Cohort::PayloadLeft).unwrap();
        assert_eq!(full.elements().elements(), [0, 1, 2, 3]);
        assert_eq!(lidar.elements().elements(), [0, 1]);
        assert_eq!(loaded.elements().elements(), [0]);
        assert_eq!(loaded.breaker(1), Some(Breaker::Payload));
        assert_eq!(loaded.breaker(2), Some(Breaker::Calibration));
        let body = Body::for_cohort(Cohort::PayloadLeft, 8.88, 0.5);
        assert!((body.mass - 9.38).abs() < 1e-14);
        assert!((body.com_y - 0.03 / 9.38).abs() < 1e-14);
        assert!((body.inertia - (0.5 + 0.5 * 0.06 * 0.06 - 0.03 * 0.03 / 9.38)).abs() < 1e-14);
    }
}
