//! Planted negative-control catalog for `frob-analyze` (`RC2-43`).

use frob_core::planted::Catalog;

pub const CATALOG: Catalog = Catalog::new("frob-analyze", &["nc-2894", "nc-2895"], &[]);
