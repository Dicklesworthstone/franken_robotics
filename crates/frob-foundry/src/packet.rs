//! Statically non-authorizing manufacturing build packets (`INV-SAFE-05`, `RCB-09`).

use frob_core::auth::PacketAuthorization;
use frob_core::m1_contracts::ModelId;
use frob_model::RobotModel;

use crate::tolerance::WorstCaseToleranceBox;

/// Manufacturing build packet whose authorization flags are statically uninhabited for `true`.
#[derive(Debug, Clone, PartialEq)]
pub struct FoundryBuildPacket {
    pub packet_name: String,
    pub model_id: ModelId,
    pub tolerance_box: WorstCaseToleranceBox,
    pub tolerance_policy: &'static str,
    pub authorization: PacketAuthorization,
    pub reality_line: &'static str,
}

impl FoundryBuildPacket {
    /// Emit canonical JSON representation of the packet's `PacketAuthorization` block.
    #[must_use]
    pub fn authorization_json(&self) -> String {
        self.authorization.to_json()
    }
}

/// Build a non-authorizing manufacturing packet enacting `ADR-KILL-TOLERANCE-M5`.
#[must_use]
pub fn build_non_authorizing_packet(
    packet_name: impl Into<String>,
    model: &RobotModel,
    tolerance_box: WorstCaseToleranceBox,
) -> FoundryBuildPacket {
    FoundryBuildPacket {
        packet_name: packet_name.into(),
        model_id: model.model_id.clone(),
        tolerance_box,
        tolerance_policy: "ADR-KILL-TOLERANCE-M5:worst-case-interval-box",
        authorization: PacketAuthorization::VALUE,
        reality_line: "reality: no-claim",
    }
}
