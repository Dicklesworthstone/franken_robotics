//! Proprioceptive estimation and truth-isolated trajectory scoring (§22).
//! Attitudes map body vectors to world. Process noise is per second in SI.

mod api;
mod qekf;
mod score;
mod statistics;

pub use api::*;
pub use qekf::{Prior, QuaternionEkf};
pub use score::*;
pub use statistics::{ChiSquare, chi_square_quantile};
