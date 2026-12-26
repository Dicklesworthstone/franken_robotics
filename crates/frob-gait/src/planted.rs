//! C-10 law defects, available only to a planted conformance build.

use frob_core::planted::Catalog;

/// Select one law defect with `FROB_PLANTED=frob-gait/<id>`.
pub const CATALOG: Catalog = Catalog::new(
    "frob-gait",
    &["ka-072", "ka-073", "cx-034", "cx-035", "skip-normality"],
    &[],
);
