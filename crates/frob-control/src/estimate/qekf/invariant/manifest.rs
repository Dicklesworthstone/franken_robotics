//! Replayable filter settings. The propagation chart and prior chart are
//! explicit even when callers request a left-chart covariance readout.

use super::{Bias, ErrorConvention, EstimateError, FEET, Prior, SensorNoise, Vector};
use frob_core::{
    canon::{CanonError, Canonical, CanonicalBytes, Object, Value, to_canonical},
    id::{Blake3, hash_blob},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SensorModel {
    Feet { capacity: usize },
    Wheels,
}

impl SensorModel {
    pub fn capacity(self) -> usize {
        match self {
            Self::Feet { capacity } => capacity,
            Self::Wheels => 0,
        }
    }
}

/// The integrated origin is the IMU, axes parallel to the body axes. The
/// measured lever is expressed from base origin to IMU in body metres.
#[derive(Clone, Debug, PartialEq)]
pub struct FilterManifest {
    pub sensors: SensorModel,
    pub convention: ErrorConvention,
    pub gravity: Vector,
    pub imu_lever: Vector,
    pub noise: SensorNoise,
    pub sensor_card: String,
    pub initial_bias: Bias,
    pub prior: Prior,
}

fn vector(object: &mut Object<'_>, name: &str, values: Vector) -> Result<(), CanonError> {
    object.array(name, |array| {
        for x in values {
            array.push_f64_shortest(x)?;
        }
        Ok(())
    })
}

impl FilterManifest {
    pub fn imperfect_invariant(&self) -> bool {
        self.prior
            .gyro_bias
            .into_iter()
            .chain(self.prior.accel_bias)
            .any(|v| v != 0.)
            || self.noise.accel_walk != 0.
            || self.noise.gyro_walk != 0.
            || self.noise.slip_factor > 1.
    }

    pub fn canonical_json(&self) -> Result<CanonicalBytes, EstimateError> {
        if self.convention == ErrorConvention::Additive
            || self.sensors.capacity() > FEET
            || self.sensors == (SensorModel::Feet { capacity: 0 })
            || self.sensor_card.trim().is_empty()
        {
            return Err(EstimateError::InvalidInput);
        }
        to_canonical(self).map_err(|_| EstimateError::InvalidInput)
    }

    pub fn digest(&self) -> Result<Blake3, EstimateError> {
        Ok(hash_blob(self.canonical_json()?.as_bytes()))
    }
}

impl Canonical for FilterManifest {
    fn write(&self, w: Value<'_>) -> Result<(), CanonError> {
        w.object(|object| {
            object.str("schema", "frob.control.filter/1")?;
            object.str(
                "kind",
                match self.sensors {
                    SensorModel::Feet { .. } => "inekf-contact",
                    SensorModel::Wheels => "inekf-wheel",
                },
            )?;
            object.str("group", "SE(2+k)(3)")?;
            object.int53("k_max", self.sensors.capacity() as i64)?;
            object.str(
                "convention",
                match self.convention {
                    ErrorConvention::RightInvariant => "right-invariant",
                    ErrorConvention::LeftInvariant => "left-invariant",
                    ErrorConvention::Additive => "additive",
                },
            )?;
            object.str("propagation_chart", "right-invariant")?;
            object.str(
                "label",
                if self.imperfect_invariant() {
                    "imperfect-invariant"
                } else {
                    "group-affine"
                },
            )?;
            object.str("sensor_card", &self.sensor_card)?;
            object.str("integrated_origin", "imu")?;
            object.str("axes", "body-parallel")?;
            vector(object, "gravity_m_s2", self.gravity)?;
            vector(object, "base_to_imu_m", self.imu_lever)?;
            vector(object, "initial_gyro_bias_rad_s", self.initial_bias.gyro)?;
            vector(object, "initial_accel_bias_m_s2", self.initial_bias.accel)?;
            object.object("diagonal_prior_world", |p| {
                vector(p, "attitude", self.prior.rotation)?;
                vector(p, "velocity", self.prior.velocity)?;
                vector(p, "position", self.prior.position)?;
                vector(p, "gyro_bias", self.prior.gyro_bias)?;
                vector(p, "accel_bias", self.prior.accel_bias)
            })?;
            let n = self.noise;
            object.object("noise_si", |p| {
                p.f64_shortest("gyro_density_squared", n.gyro)?;
                p.f64_shortest("accel_density_squared", n.accel)?;
                p.f64_shortest("gyro_walk_variance_per_s", n.gyro_walk)?;
                p.f64_shortest("accel_walk_variance_per_s", n.accel_walk)?;
                p.f64_shortest("contact_walk_variance_per_s", n.contact_walk)?;
                p.f64_shortest("kinematic_variance", n.lever)?;
                p.f64_shortest("slip_threshold_m_s", n.slip_mps)?;
                p.f64_shortest("downweight_factor", n.slip_factor)
            })
        })
    }
}
