//! Simulation campaign lowering into `frob-arena` suites (`N25a-01`, `INV-AUGUR-06`).

/// Campaign execution tier requested by a simulation subproblem.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CampaignTier {
    BatchCpu,
    RefereeStrict,
}
