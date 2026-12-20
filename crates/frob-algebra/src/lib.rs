//! Finite-group representation theory ($C_2$, $D_2$, $D_n$), Reynolds isotypic projection,
//! runtime equivariance defect detection, and exact dense linear fallback (`RCB-07B`, Lever M5).

#![forbid(unsafe_code)]

#[cfg(all(feature = "conformance", not(debug_assertions)))]
compile_error!(
    "frob-algebra: conformance mutation features are forbidden in release builds (N38b-04)"
);

pub mod blocks;
pub mod dense;
pub mod field;
pub mod group;
pub mod isotypic_block;
pub mod reynolds;
pub mod symmetry;

pub use blocks::irreps;
#[cfg(feature = "frontier-blocks")]
pub use blocks::{EquivariantLinear, LayerCache, regular};
pub use dense::{AlgebraError, DenseMatrix, PreparedDense, solve_dense};
pub use group::{FiniteGroup, GroupAction, RealCharacter, SignedPermOp};
pub use isotypic_block::{
    BlockPolicy, CheckedSolve, DenseReason, IsotypicBlockSolve, PreparedAction, PreparedSolve,
    solve_isotypic_or_bypass,
};
pub use reynolds::{
    DEFAULT_SYMMETRY_TOL, IsotypicProjector, ReynoldsMode, equivariance_defect, reynolds_projectors,
};
