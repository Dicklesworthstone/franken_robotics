//! Parity on controller channels induced by the acquired design.
//!
//! The site permutation and signed joint, motor and observation maps come
//! from the same checked element. These maps relate two experiments. They
//! never authorize tying gains in one live context (that requires Γ_use).
//!
//! A reflection is a design isometry, outside the rigid frame group.
//! ```compile_fail,E0277
//! use frob_lie::{Isometry, Se3};
//! let mirror = Isometry::from_signed_axes([[1,0,0],[0,-1,0],[0,0,1]]).unwrap();
//! let _: Se3 = mirror.into();
//! ```

use super::Error;
use frob_algebra::SignedPermOp;
use frob_algebra::group::context::{Frame, ObsGroup};
use frob_lie::Isometry;

mod step;
pub use step::{StepControl, step_residual};

/// Exact signed-axis isometry, including the determinant. Non-cardinal
/// spoke turns do not admit a signed permutation on Cartesian components.
pub fn isometry(frame: Frame) -> Result<Isometry, Error> {
    let mut rows = [[0; 3]; 3];
    for (j, e) in [[1, 0, 0], [0, 1, 0], [0, 0, 1]].into_iter().enumerate() {
        let column = frame.grid_vector(e, false).ok_or(Error::Invalid(
            "action has no exact Cartesian signed-axis representation",
        ))?;
        for (row, value) in rows.iter_mut().zip(column) {
            row[j] = i8::try_from(value).map_err(|_| Error::Invalid("invalid signed axis"))?;
        }
    }
    let p = Isometry::from_signed_axes(rows).map_err(|_| Error::Invalid("invalid isometry"))?;
    if p.parity().sign() != frame.determinant() {
        return Err(Error::Invalid("inconsistent action parity"));
    }
    Ok(p)
}

#[derive(Debug)]
pub struct Action<'a> {
    frame: Frame,
    sites: &'a [usize],
    joints: &'a SignedPermOp,
    observations: &'a SignedPermOp,
    motors: &'a SignedPermOp,
}

impl<'a> Action<'a> {
    /// Discovery has compared the axial image of each screw to the
    /// destination's declared axis and checked both transmission signs.
    /// Preserve the *actual* tensor ordering, including reversed gears.
    pub fn new(group: &'a ObsGroup, g: usize) -> Result<Self, Error> {
        let (sites, joints) = group.physical(g)?;
        let (observations, motors) = group.channels(g)?;
        Ok(Self {
            frame: Frame::new(group.elements().parent(), g)?,
            sites,
            joints,
            observations,
            motors,
        })
    }

    pub fn cartesian(&self) -> Result<Isometry, Error> {
        isometry(self.frame)
    }

    #[must_use]
    pub const fn sites(&self) -> &'a [usize] {
        self.sites
    }

    #[must_use]
    pub const fn positions(&self) -> &'a SignedPermOp {
        self.joints
    }

    #[must_use]
    pub const fn velocities(&self) -> &'a SignedPermOp {
        self.joints
    }

    #[must_use]
    pub const fn observations(&self) -> &'a SignedPermOp {
        self.observations
    }

    #[must_use]
    pub const fn actuators(&self) -> &'a SignedPermOp {
        self.motors
    }
}
