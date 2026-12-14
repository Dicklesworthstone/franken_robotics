//! Explicit covering charts for rotation logarithms and inverse retractions.
//!
//! A chart coordinate belongs to `b^-1 g`, where `b` is the selected base
//! rotation. Call the matching restore method to reconstruct the original
//! element. Selecting a covering chart never silently changes the input pose.

use fs_ga::{Quat, Se3, So3, So3Tangent, Twist, Vec3};
use fs_math::det;

use crate::traits::{LieError, LieGroup};

/// Principal logarithm and inverse-Cayley exclusion distance from pi.
pub const LOG_CUT_MARGIN_RAD: f64 = 1.0 / 1_048_576.0;

/// Conditioning margin for an inverse retraction differential.
pub const INVERSE_DIFFERENTIAL_CUT_MARGIN_RAD: f64 = 1.0 / 1_024.0;

/// C-02 chart transitions reserve a wider overlap than a standalone log.
pub const LOOP_CUT_MARGIN_RAD: f64 = 1.0e-3;

/// Four overlapping charts, based at identity and the three axial half-turns.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RotationChart {
    Identity,
    HalfTurnX,
    HalfTurnY,
    HalfTurnZ,
}

/// Diagnostic metadata for `FROB-REF-213`, retaining the original group element.
///
/// This is refusal data, not a second vector, quaternion, or pose representation.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ChartCut {
    pub operation: &'static str,
    /// Original host quaternion, before changing charts, in (w, x, y, z) order.
    pub quaternion: [f64; 4],
    /// Original host translation for SE(3), or None for SO(3).
    pub translation: Option<[f64; 3]>,
    pub margin_rad: f64,
    pub requested_chart: RotationChart,
    /// Admission mask in [Identity, HalfTurnX, HalfTurnY, HalfTurnZ] order.
    pub covering_charts: [bool; 4],
    pub suggested_chart: RotationChart,
}

impl RotationChart {
    pub const ALL: [Self; 4] = [
        Self::Identity,
        Self::HalfTurnX,
        Self::HalfTurnY,
        Self::HalfTurnZ,
    ];

    /// Choose the largest absolute quaternion component, with ties in ALL order.
    /// The local rotation angle is at most 2*pi/3 for every unit quaternion.
    #[must_use]
    pub fn covering(rotation: So3) -> Self {
        let q = components(rotation);
        let mut best = 0;
        for index in 1..4 {
            if q[index].abs() > q[best].abs() {
                best = index;
            }
        }
        Self::ALL[best]
    }

    /// The host rotation at the origin of this chart.
    pub fn base(self) -> Result<So3, LieError> {
        let mut q = [0.0; 4];
        q[self.index()] = 1.0;
        So3::try_from_quat(Quat {
            w: q[0],
            x: q[1],
            y: q[2],
            z: q[3],
        })
        .map_err(LieError::from)
    }

    /// Logarithm of b^-1 R in this chart, retaining R in any refusal payload.
    pub fn log_rotation(self, rotation: So3) -> Result<So3Tangent, LieError> {
        check_in_chart(rotation, None, self, LOG_CUT_MARGIN_RAD, "So3::log")?;
        Ok(self.local_rotation(rotation)?.log())
    }

    /// Log for a change of charts. Check the supplied element in the requested
    /// chart before computing coordinates, including for nonidentity bases.
    pub fn transition_rotation(self, rotation: So3) -> Result<So3Tangent, LieError> {
        check_in_chart(rotation, None, self, LOOP_CUT_MARGIN_RAD, "So3::transition")?;
        Ok(self.local_rotation(rotation)?.log())
    }

    /// Pose counterpart of [`Self::transition_rotation`]. The refusal carries
    /// the original translation in world axes.
    pub fn transition_pose(self, pose: Se3) -> Result<Twist, LieError> {
        check_in_chart(
            pose.rotation(),
            Some(pose.translation()),
            self,
            LOOP_CUT_MARGIN_RAD,
            "Se3::transition",
        )?;
        Ok(self.local_pose(pose)?.log())
    }

    /// Logarithm of (b, 0)^-1 g; both rotation and translation change frame.
    pub fn log_pose(self, pose: Se3) -> Result<Twist, LieError> {
        check_in_chart(
            pose.rotation(),
            Some(pose.translation()),
            self,
            LOG_CUT_MARGIN_RAD,
            "Se3::log",
        )?;
        Ok(self.local_pose(pose)?.log())
    }

    /// Inverse Cayley coordinates of b^-1 R in this chart.
    pub fn cay_inv_rotation(self, rotation: So3) -> Result<So3Tangent, LieError> {
        check_in_chart(rotation, None, self, LOG_CUT_MARGIN_RAD, "So3::cay_inv")?;
        <So3 as LieGroup>::cay_inv(self.local_rotation(rotation)?)
            .map_err(|error| self.original_error(error, rotation, None))
    }

    /// Inverse Cayley coordinates of (b, 0)^-1 g in this chart.
    pub fn cay_inv_pose(self, pose: Se3) -> Result<Twist, LieError> {
        check_in_chart(
            pose.rotation(),
            Some(pose.translation()),
            self,
            LOG_CUT_MARGIN_RAD,
            "Se3::cay_inv",
        )?;
        <Se3 as LieGroup>::cay_inv(self.local_pose(pose)?)
            .map_err(|error| self.original_error(error, pose.rotation(), Some(pose.translation())))
    }

    /// Reconstruct R = b R_local after exponentiating or retracting coordinates.
    pub fn restore_rotation(self, local: So3) -> Result<So3, LieError> {
        self.base()?.compose(local).map_err(LieError::from)
    }

    /// Reconstruct g = (b, 0) g_local, including the original translation frame.
    pub fn restore_pose(self, local: Se3) -> Result<Se3, LieError> {
        Se3::from_parts(self.base()?, Vec3::new(0.0, 0.0, 0.0))?
            .compose(local)
            .map_err(LieError::from)
    }

    fn local_rotation(self, rotation: So3) -> Result<So3, LieError> {
        self.base()?
            .inverse()
            .compose(rotation)
            .map_err(LieError::from)
    }

    fn local_pose(self, pose: Se3) -> Result<Se3, LieError> {
        Se3::from_parts(self.base()?.inverse(), Vec3::new(0.0, 0.0, 0.0))?
            .compose(pose)
            .map_err(LieError::from)
    }

    const fn index(self) -> usize {
        match self {
            Self::Identity => 0,
            Self::HalfTurnX => 1,
            Self::HalfTurnY => 2,
            Self::HalfTurnZ => 3,
        }
    }

    fn original_error(self, error: LieError, rotation: So3, translation: Option<Vec3>) -> LieError {
        match error {
            LieError::ChartCut(cut) => LieError::ChartCut(cut_payload(
                rotation,
                translation,
                self,
                cut.margin_rad,
                cut.operation,
            )),
            other => other,
        }
    }
}

pub(crate) fn check_cut(
    rotation: So3,
    translation: Option<Vec3>,
    margin: f64,
    operation: &'static str,
) -> Result<(), LieError> {
    check_in_chart(
        rotation,
        translation,
        RotationChart::Identity,
        margin,
        operation,
    )
}

fn check_in_chart(
    rotation: So3,
    translation: Option<Vec3>,
    chart: RotationChart,
    margin: f64,
    operation: &'static str,
) -> Result<(), LieError> {
    if covering_mask(rotation, margin)[chart.index()] {
        Ok(())
    } else {
        Err(LieError::ChartCut(cut_payload(
            rotation,
            translation,
            chart,
            margin,
            operation,
        )))
    }
}

fn cut_payload(
    rotation: So3,
    translation: Option<Vec3>,
    chart: RotationChart,
    margin: f64,
    operation: &'static str,
) -> ChartCut {
    ChartCut {
        operation,
        quaternion: components(rotation),
        translation: translation.map(|p| [p.x, p.y, p.z]),
        margin_rad: margin,
        requested_chart: chart,
        covering_charts: covering_mask(rotation, margin),
        suggested_chart: RotationChart::covering(rotation),
    }
}

fn components(rotation: So3) -> [f64; 4] {
    let q = rotation.as_quat();
    [q.w, q.x, q.y, q.z]
}

fn covering_mask(rotation: So3, margin: f64) -> [bool; 4] {
    // Left multiplication by each axial half-turn permutes quaternion
    // components up to sign. Include the host's admitted unit-norm defect:
    // |q_scalar| / |q| > sin(margin/2) is exactly the angular margin test.
    let q = components(rotation);
    let norm = det::sqrt(q.iter().map(|value| value * value).sum());
    let threshold = norm * det::sin(0.5 * margin);
    q.map(|value| value.abs() > threshold)
}
