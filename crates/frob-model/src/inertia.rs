//! `C-03` physical rigid-body inertia cone validation (`RCB-07A`).

use std::fmt;

use frob_core::qty::Mass;

/// Principal moments of inertia `(I_xx, I_yy, I_zz)` in `kg*m^2`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PrincipalInertia {
    pub ixx: f64,
    pub iyy: f64,
    pub izz: f64,
}

/// Deterministic `C-03` inertia cone violations.
#[derive(Debug, Clone, PartialEq)]
pub enum InertiaError {
    NonPositiveMass { mass_kg: f64 },
    NonPositiveMoment { axis: &'static str, value: f64 },
    TriangleInequalityViolation { ixx: f64, iyy: f64, izz: f64 },
}

impl fmt::Display for InertiaError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NonPositiveMass { mass_kg } => {
                write!(f, "C-03 violation: mass must be > 0 (got {mass_kg} kg)")
            }
            Self::NonPositiveMoment { axis, value } => {
                write!(
                    f,
                    "C-03 violation: principal inertia {axis} must be > 0 (got {value})"
                )
            }
            Self::TriangleInequalityViolation { ixx, iyy, izz } => write!(
                f,
                "C-03 violation: triangle inequality failed for ({ixx}, {iyy}, {izz})"
            ),
        }
    }
}

impl std::error::Error for InertiaError {}

impl PrincipalInertia {
    /// Validate `C-03` physical realizability: positive mass, SPD moments, and strict
    /// triangle inequalities `I_x + I_y > I_z`, `I_y + I_z > I_x`, `I_z + I_x > I_y`.
    pub fn validate(self, mass: Mass) -> Result<Self, InertiaError> {
        let m = mass.value();
        if !m.is_finite() || m <= 0.0 {
            return Err(InertiaError::NonPositiveMass { mass_kg: m });
        }
        for (axis, val) in [("Ixx", self.ixx), ("Iyy", self.iyy), ("Izz", self.izz)] {
            if !val.is_finite() || val <= 0.0 {
                return Err(InertiaError::NonPositiveMoment { axis, value: val });
            }
        }
        if self.ixx + self.iyy <= self.izz
            || self.iyy + self.izz <= self.ixx
            || self.izz + self.ixx <= self.iyy
        {
            return Err(InertiaError::TriangleInequalityViolation {
                ixx: self.ixx,
                iyy: self.iyy,
                izz: self.izz,
            });
        }
        Ok(self)
    }
}
