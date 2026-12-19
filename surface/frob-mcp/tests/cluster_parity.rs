#![forbid(unsafe_code)]

//! `<= 7`-tool MCP cluster cap & bit-for-bit `frob-verbs` registry parity tests
//! (`RCB-12`, `RCB-13`, `RCB-T04`), including planted 8th-tool negative control.

use frob_mcp::clusters::{
    ClusterError, McpCluster, all_clusters, validate_clusters,
    weights_wm::{WEIGHTS_WM_CLUSTERS, record_frontier_mcp_call},
};
use frob_verbs::frontier_wire::{WEIGHTS_VERBS, WM_VERBS, verify_frontier_cluster_partition};
use frob_verbs::registry::{MAX_TOOLS_PER_TASK_CLUSTER, VERBS, lookup_entry_json};

#[test]
fn mcp_clusters_obey_cap_7_match_verbs_registry_and_reject_8th_tool() {
    assert_eq!(MAX_TOOLS_PER_TASK_CLUSTER, 7);
    assert!(verify_frontier_cluster_partition());

    // 1. All registered clusters pass <= 7 cap and match frob_verbs::registry::VERBS bit-for-bit
    let clusters = all_clusters();
    let resolved = validate_clusters(&clusters).expect("all registered clusters valid");
    assert_eq!(
        resolved.len(),
        VERBS.len(),
        "MCP clusters must cover every registered verb in registries/verbs.toml"
    );
    let mut cluster_names = std::collections::BTreeSet::new();
    for c in &clusters {
        assert!(
            cluster_names.insert(c.name.as_ref()),
            "duplicate MCP cluster name `{}`",
            c.name
        );
        assert!(
            c.verbs.len() <= MAX_TOOLS_PER_TASK_CLUSTER,
            "cluster {} exceeded cap 7",
            c.name
        );
        for &v in c.verbs.as_ref() {
            let entry_json = lookup_entry_json(v).expect("registered verb JSON schema");
            assert!(entry_json.contains(v));
        }
    }

    // 2. All 19 Frontier weights.* / wm.* verbs are covered by WEIGHTS_WM_CLUSTERS & mint provenance
    assert_eq!(WEIGHTS_WM_CLUSTERS.len(), 4);
    for &v in WEIGHTS_VERBS.iter().chain(WM_VERBS.iter()) {
        let receipt = record_frontier_mcp_call(v, "k-parity-1", "m:cart-75", 42, b"payload")
            .expect("frontier receipt");
        assert_eq!(receipt.verb, v);
        assert!(!receipt.authorization.execution_authorized.as_bool());
    }

    // 3. Negative control: planting an 8th tool in a cluster MUST fail ClusterError::ExceedsCap
    let bloated = McpCluster::static_cluster(
        "planted-8-tool-cluster",
        "Negative control exceeding 7-tool cap",
        &[
            "weights.inspect",
            "weights.diff",
            "weights.xray",
            "weights.dormant",
            "weights.patch",
            "weights.compose",
            "weights.bisect",
            "weights.eval",
        ],
    );
    assert!(matches!(
        validate_clusters(&[bloated]).expect_err("8 tools must fail cluster cap"),
        ClusterError::ExceedsCap {
            tool_count: 8,
            max_allowed: 7,
            ..
        }
    ));

    // 4. Negative control: cross-cluster duplicate verb MUST fail ClusterError::DuplicateTool
    let dup_a = McpCluster::static_cluster("dup-a", "Duplicate A", &["doctor"]);
    let dup_b = McpCluster::static_cluster("dup-b", "Duplicate B", &["doctor"]);
    assert!(matches!(
        validate_clusters(&[dup_a, dup_b]).expect_err("cross-cluster duplicate must fail"),
        ClusterError::DuplicateTool { .. }
    ));

    // 5. Negative control: unregistered or retired verb names MUST fail ClusterError::UnregisteredVerb
    const BAD_VERBS: &[&[&str]] = &[
        &["design.nonexistent_flag"],
        &["eval.audit"],
        &["eval.rankcheck"],
        &["cert.bundle"],
    ];
    for verbs in BAD_VERBS {
        let bogus = McpCluster::static_cluster(
            "planted-unknown-or-retired-verb",
            "Negative control for unknown or retired verb",
            verbs,
        );
        assert!(matches!(
            validate_clusters(&[bogus]).expect_err("unknown/retired verb must fail"),
            ClusterError::UnregisteredVerb { .. }
        ));
    }
}
