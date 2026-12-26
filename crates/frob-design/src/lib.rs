//! `.fbot` DSL parser, dimensional unit checker, and algebraic bidirectional typed-edit
//! lens engine (`RCB-07A`, §14, §6.2).

#![forbid(unsafe_code)]

#[cfg(all(
    any(feature = "conformance", feature = "planted"),
    not(debug_assertions)
))]
compile_error!(
    "frob-design: conformance / planted features are forbidden in release builds (N38b-04, RC2-43)"
);

pub mod document;
pub mod kinematics;
pub mod lens;
pub mod parser;
#[cfg(feature = "planted")]
pub mod planted;

pub use document::{Design, DesignError, Family};

pub use lens::{FieldValue, LensError, get_field, put_field};
pub use parser::{
    DesignDiagnostic, Dimension, FbotDocument, ParsedUnitQuantity, SiUnit, parse_fbot,
    render_canonical_fbot,
};
