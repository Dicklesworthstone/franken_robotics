//! 3D Lorentz-cone Coulomb SOCP contact solver, Sherman-Morrison-Woodbury Delassus updates,
//! contact dissipation accounting, and Cache-Oblivious Van Emde Boas broadphase (`RCB-07B`).

#![forbid(unsafe_code)]

pub mod cone;
pub mod delassus_woodbury;
pub mod event;
pub mod socp_newton;
pub mod veb_bvh;

pub use cone::{LorentzImpulse, project_lorentz_cone};
pub use delassus_woodbury::{WoodburyError, woodbury_rank1_update};
pub use event::ContactEvent;
pub use socp_newton::{ContactProblem, ContactSolution, ContactSolverError, solve_lorentz_socp};
pub use veb_bvh::{Aabb3, VebBvh, brute_force_pairs};
