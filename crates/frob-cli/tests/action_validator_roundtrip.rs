#![deny(unsafe_code)]

//! Integration tests for `RCB-13` mechanical `next_actions[]` / `repairs[]`
//! command round-trip validator and `<= 7`-tool MCP cluster cap.

use frob_cli::action_validator::{
    ActionSpec, ActionValidationError, MAX_MCP_TOOLS_PER_CLUSTER, validate_action_command,
    validate_mcp_cluster,
};

#[test]
fn validates_real_linked_m0_verbs_and_rejects_bogus_flags() {
    let ok = validate_action_command(&ActionSpec {
        command: "frob doctor --json".to_owned(),
        availability: None,
        required_feature: None,
    });
    assert_eq!(ok.as_deref(), Ok("doctor"));

    let ok_cap = validate_action_command(&ActionSpec {
        command: "frob capabilities --json".to_owned(),
        availability: None,
        required_feature: None,
    });
    assert_eq!(ok_cap.as_deref(), Ok("capabilities"));

    // Negative control 1: bogus flag MUST fail schema parsing immediately
    let bogus = validate_action_command(&ActionSpec {
        command: "frob doctor --nonexistent-flag 123".to_owned(),
        availability: None,
        required_feature: None,
    });
    assert!(matches!(
        bogus,
        Err(ActionValidationError::InvalidArguments { .. })
    ));

    // Negative control 2: retired Convention 16 flag `--idempotency-key` MUST fail
    let retired = validate_action_command(&ActionSpec {
        command: "frob doctor --idempotency-key k1".to_owned(),
        availability: None,
        required_feature: None,
    });
    assert!(matches!(
        retired,
        Err(ActionValidationError::Convention16Violation { .. })
    ));
}

#[test]
fn mcp_cluster_cap_enforces_at_most_seven_registered_tools() {
    assert_eq!(MAX_MCP_TOOLS_PER_CLUSTER, 7);
    let valid_operator = ["doctor", "capabilities", "schema", "robot-docs"];
    assert!(validate_mcp_cluster("operator", &valid_operator).is_ok());

    // Negative control: planting an 8th tool into a cluster MUST fail immediately
    let eight_tools = [
        "doctor",
        "capabilities",
        "schema",
        "robot-docs",
        "weights.inspect",
        "weights.xray",
        "weights.patch",
        "weights.diff",
    ];
    assert!(matches!(
        validate_mcp_cluster("overflow-cluster", &eight_tools),
        Err(ActionValidationError::ClusterCapExceeded { count: 8, max: 7, .. })
    ));
}
