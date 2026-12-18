//! Simulation campaign lowering into `frob-arena` suites (`N25a-01`, `INV-AUGUR-06`, `RCB-07E`).

/// Campaign execution tier requested by a simulation subproblem.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CampaignTier {
    BatchCpu,
    RefereeStrict,
}

/// Lowered Arena campaign plan bounding seed count and tier posture (`INV-AUGUR-06`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CampaignPlan {
    pub tier: CampaignTier,
    pub world_family: String,
    pub seed_count: u64,
    pub fixed_n: bool,
}

impl CampaignPlan {
    /// True when the lowered campaign has non-empty seed budget and valid world family.
    #[must_use]
    pub fn is_runnable(&self) -> bool {
        self.seed_count > 0 && !self.world_family.trim().is_empty()
    }
}
