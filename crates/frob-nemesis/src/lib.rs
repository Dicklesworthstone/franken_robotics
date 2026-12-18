//! Lineage-Driven Fault Injection (`LDFI`, §13.13, `RCB-18`, Lever M12, Layer 5 rank 3).

#![forbid(unsafe_code)]

pub mod ldfi;

pub use ldfi::{
    LDFI_MAX_VARS, LdfiMode, LdfiSearchOutcome, ProvenanceLineage, ldfi_search_faults,
    minimal_hitting_sets,
};
