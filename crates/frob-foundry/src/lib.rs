//! Worst-case interval tolerance stack-up (`ADR-KILL-TOLERANCE-M5`) and statically
//! non-authorizing manufacturing build packets (`RCB-09`, `INV-SAFE-05`, Layer 5 rank 6).

#![forbid(unsafe_code)]

pub mod packet;
pub mod tolerance;

pub use packet::{FoundryBuildPacket, build_non_authorizing_packet};
pub use tolerance::{ToleranceContributor, WorstCaseToleranceBox, compute_worst_case_stackup};
