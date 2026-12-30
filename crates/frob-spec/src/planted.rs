//! Planted negative-control defects of `frob-spec` (`RC2-43`).

use frob_core::planted::Catalog;

/// All runtime-selected planted defects owned by `frob-spec`.
pub const CATALOG: Catalog = Catalog::new("frob-spec", &["nc-2904", "nc-2905", "nc-2906"], &[]);
