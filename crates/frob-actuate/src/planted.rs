//! Planted negative-control catalog for `frob-actuate` (`RC2-43`).

use frob_core::planted::Catalog;

pub const CATALOG: Catalog = Catalog::new("frob-actuate", &["cx-262"], &[]);
