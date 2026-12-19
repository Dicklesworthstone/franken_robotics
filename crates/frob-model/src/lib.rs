//! Articulated rigid-body kinematic tree, `C-03` inertia cone validator, compile-time
//! symmetry detector, and deterministic content-addressed `ModelId` (`RCB-07A`).

#![forbid(unsafe_code)]

pub mod inertia;
pub mod kinematics;
pub mod model;

pub use inertia::{InertiaError, PrincipalInertia};
pub use model::{
    JointKind, JointSpec, LinkSpec, ModelError, RobotModel, detect_symmetry_group,
    threshold_cart_model,
};
