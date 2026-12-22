#![deny(unsafe_code)]

//! Integration tests for `RCB-13` mechanical `next_actions[]` / `repairs[]`
//! command round-trip validator and `<= 7`-tool MCP cluster cap.

use std::collections::BTreeMap;
use std::process::Command;

use frob_cli::action_validator::{
    ActionSpec, ActionValidationError, MAX_MCP_TOOLS_PER_CLUSTER, validate_action_command,
    validate_mcp_cluster,
};
use frob_verbs::envelope::{Schema, Tree};
use frob_verbs::registry::VERBS;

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

    // Negative control 1: bogus flag MUST fail schema parsing immediately with parameter + reason
    let bogus = validate_action_command(&ActionSpec {
        command: "frob doctor --nonexistent-flag 123".to_owned(),
        availability: None,
        required_feature: None,
    });
    assert!(matches!(
        bogus,
        Err(ActionValidationError::InvalidArguments { ref detail, .. }) if detail.contains(':')
    ));

    // Global --explain-level 0..3 passes validation; out-of-range or missing value fails closed
    let ok_explain = validate_action_command(&ActionSpec {
        command: "frob doctor --explain-level 2".to_owned(),
        availability: None,
        required_feature: None,
    });
    assert_eq!(ok_explain.as_deref(), Ok("doctor"));

    let ok_explain_eq = validate_action_command(&ActionSpec {
        command: "frob capabilities --explain-level=3 --json".to_owned(),
        availability: None,
        required_feature: None,
    });
    assert_eq!(ok_explain_eq.as_deref(), Ok("capabilities"));

    let bad_explain = validate_action_command(&ActionSpec {
        command: "frob doctor --explain-level 4".to_owned(),
        availability: None,
        required_feature: None,
    });
    assert!(matches!(
        bad_explain,
        Err(ActionValidationError::InvalidArguments { .. })
    ));

    let missing_explain = validate_action_command(&ActionSpec {
        command: "frob doctor --explain-level --json".to_owned(),
        availability: None,
        required_feature: None,
    });
    assert!(matches!(
        missing_explain,
        Err(ActionValidationError::InvalidArguments { .. })
    ));

    // Negative control 2: retired Convention 16 flags MUST fail in both space and `=` forms
    for bad_cmd in [
        "frob doctor --idempotency-key k1",
        "frob doctor --idempotency-key=k1",
        "frob doctor --op run",
        "frob doctor --op=run",
        "frob doctor --wait-ms 500",
        "frob doctor --wait-ms=500",
    ] {
        let retired = validate_action_command(&ActionSpec {
            command: bad_cmd.to_owned(),
            availability: None,
            required_feature: None,
        });
        assert!(
            matches!(
                retired,
                Err(ActionValidationError::Convention16Violation { .. })
            ),
            "expected Convention16Violation for `{bad_cmd}`, got {retired:?}"
        );
    }

    let ok_session = validate_action_command(&ActionSpec {
        command: "frob doctor --session sess-1 --json".to_owned(),
        availability: None,
        required_feature: None,
    });
    assert_eq!(ok_session.as_deref(), Ok("doctor"));
}

#[test]
fn live_frob_doctor_repairs_and_capabilities_examples_roundtrip_validate() {
    let frob_bin = env!("CARGO_BIN_EXE_frob");

    // 1. Live `frob doctor --json`: every axis repair command MUST round-trip validate.
    let doc_out = Command::new(frob_bin)
        .args(["doctor", "--json"])
        .output()
        .expect("spawn frob doctor --json");
    assert_eq!(
        doc_out.status.code(),
        Some(0),
        "frob doctor --json stderr: {}",
        String::from_utf8_lossy(&doc_out.stderr)
    );
    let doc_env = Tree::parse(&doc_out.stdout).expect("parse doctor JSON envelope");
    let doc_res = doc_env.get("result").expect("doctor result");
    let mut repair_count = 0usize;
    for axis in [
        "stack_lock",
        "sibling_canary",
        "mujoco_oracle",
        "envelope_class",
        "linked_verbs_ratio",
    ] {
        let repairs = doc_res
            .get(axis)
            .and_then(|s| s.get("repairs"))
            .and_then(Tree::as_array)
            .unwrap_or_else(|| panic!("doctor axis `{axis}` missing repairs[]"));
        assert!(
            !repairs.is_empty(),
            "doctor axis `{axis}` has empty repairs[]"
        );
        for r in repairs {
            let cmd = r.as_str().expect("repair command string");
            validate_action_command(&ActionSpec {
                command: cmd.to_owned(),
                availability: None,
                required_feature: None,
            })
            .unwrap_or_else(|e| panic!("doctor axis `{axis}` repair `{cmd}` failed: {e:?}"));
            repair_count += 1;
        }
    }
    assert!(
        repair_count >= 5,
        "expected >= 5 doctor repairs, got {repair_count}"
    );

    // 2. Live `frob capabilities --json`: every linked verb's examples MUST validate,
    //    and every unlinked verb's example MUST fail closed without `not-in-build` metadata.
    let cap_out = Command::new(frob_bin)
        .args(["capabilities", "--json"])
        .output()
        .expect("spawn frob capabilities --json");
    assert_eq!(
        cap_out.status.code(),
        Some(0),
        "frob capabilities --json stderr: {}",
        String::from_utf8_lossy(&cap_out.stderr)
    );
    let cap_env = Tree::parse(&cap_out.stdout).expect("parse capabilities JSON envelope");
    let caps = cap_env
        .get("result")
        .and_then(|r| r.get("capabilities"))
        .and_then(Tree::as_array)
        .expect("capabilities array");
    let mut linked_examples = 0usize;
    let mut unlinked_examples = 0usize;
    // `frob.capabilities.out/1` has two row shapes: kernel rows (`kind` is
    // `kernel`, no `verb`, no `examples`) and verb rows, whose `kind` is the
    // registry's (`read`, `run`, `mutate`, `admin`). Only kernel rows are skipped;
    // the verb rows must name every registered verb exactly once with its kind, so
    // a row that lost its `verb`, or a duplicate standing in for a missing verb,
    // fails here.
    let mut verb_kinds: BTreeMap<String, String> = BTreeMap::new();
    for row in caps {
        let kind = row.get("kind").and_then(Tree::as_str).expect("row kind");
        if kind == "kernel" {
            assert!(
                row.get("verb").is_none() && row.get("id").and_then(Tree::as_str).is_some(),
                "kernel row must carry an id and no verb"
            );
            continue;
        }
        let verb = row.get("verb").and_then(Tree::as_str).expect("verb name");
        assert!(
            verb_kinds
                .insert(verb.to_owned(), kind.to_owned())
                .is_none(),
            "verb `{verb}` has more than one capabilities row"
        );
        let linked = row
            .get("linked")
            .and_then(Tree::as_bool)
            .expect("linked bool");
        let examples = row
            .get("examples")
            .and_then(Tree::as_array)
            .expect("examples array");
        for ex in examples {
            let cmd = ex.as_str().expect("example string");
            if linked {
                let matched = validate_action_command(&ActionSpec {
                    command: cmd.to_owned(),
                    availability: None,
                    required_feature: None,
                })
                .unwrap_or_else(|e| panic!("linked verb `{verb}` example `{cmd}` failed: {e:?}"));
                assert_eq!(matched, verb);
                linked_examples += 1;
            } else {
                let err = validate_action_command(&ActionSpec {
                    command: cmd.to_owned(),
                    availability: None,
                    required_feature: None,
                });
                assert!(
                    matches!(
                        err,
                        Err(ActionValidationError::UnlinkedVerbWithoutAvailability { .. })
                    ),
                    "unlinked verb `{verb}` example `{cmd}` should fail closed without availability, got {err:?}"
                );
                let ok_marked = validate_action_command(&ActionSpec {
                    command: cmd.to_owned(),
                    availability: Some("not-in-build".to_owned()),
                    required_feature: Some("referee".to_owned()),
                })
                .unwrap_or_else(|e| {
                    panic!(
                        "unlinked verb `{verb}` marked not-in-build example `{cmd}` failed: {e:?}"
                    )
                });
                assert_eq!(ok_marked, verb);
                unlinked_examples += 1;
            }
        }
    }
    let registered: BTreeMap<String, String> = VERBS
        .iter()
        .map(|e| (e.name.to_owned(), e.kind.to_string()))
        .collect();
    assert_eq!(
        verb_kinds, registered,
        "the capabilities rows must name every registered verb once, with its registry kind"
    );
    assert!(
        linked_examples >= 20,
        "expected >= 20 linked examples validated, got {linked_examples}"
    );
    assert!(
        unlinked_examples >= 1,
        "expected >= 1 unlinked verb example checked, got {unlinked_examples}"
    );

    // The output schema states the two row shapes: the live result validates, and dropping
    // `verb` from a verb row, or `kind` from either kind of row, makes it invalid.
    let schema_path = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../schemas/verbs/frob.capabilities.out.1.json"
    );
    let schema = Schema::compile_json(
        &std::fs::read_to_string(schema_path).expect("read frob.capabilities.out.1.json"),
    )
    .expect("capabilities output schema compiles");
    let result = cap_env.get("result").expect("result").clone();
    if let Err(v) = schema.validate(&result) {
        panic!("live capabilities result violates its schema: {v:?}");
    }
    let without = |kernel: bool, field: &str| {
        let mut doc = result.clone();
        let Tree::Obj(members) = &mut doc else {
            panic!("result object")
        };
        let (_, Tree::Arr(rows)) = members
            .iter_mut()
            .find(|(k, _)| k == "capabilities")
            .expect("capabilities member")
        else {
            panic!("capabilities array")
        };
        let row = rows
            .iter_mut()
            .find(|r| (r.get("kind").and_then(Tree::as_str) == Some("kernel")) == kernel)
            .expect("a row of this shape");
        let Tree::Obj(fields) = row else {
            panic!("row object")
        };
        let before = fields.len();
        fields.retain(|(k, _)| k != field);
        assert_eq!(fields.len(), before - 1, "row had `{field}`");
        doc
    };
    for (kernel, field) in [(false, "verb"), (false, "kind"), (true, "kind")] {
        let shape = if kernel { "kernel" } else { "verb" };
        assert!(
            schema.validate(&without(kernel, field)).is_err(),
            "a {shape} row without `{field}` must not validate"
        );
    }
}

#[test]
fn every_registered_task_cluster_obeys_seven_tool_cap() {
    let mut clusters: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
    for entry in &VERBS {
        for &cluster in entry.task_clusters {
            clusters.entry(cluster).or_default().push(entry.name);
        }
    }
    assert!(
        clusters.len() >= 10,
        "expected >= 10 registered task clusters, got {}",
        clusters.len()
    );
    for (cluster, verbs) in &clusters {
        validate_mcp_cluster(cluster, verbs).unwrap_or_else(|e| {
            panic!(
                "registered task cluster `{cluster}` ({verbs:?}) violated MCP cluster cap: {e:?}"
            )
        });
    }

    assert!(matches!(
        validate_mcp_cluster("dup", &["doctor", "doctor"]),
        Err(ActionValidationError::DuplicateClusterTool { .. })
    ));
    assert!(matches!(
        validate_mcp_cluster("bogus", &["doctor", "nonexistent.verb"]),
        Err(ActionValidationError::UnregisteredMcpTool { .. })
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
        Err(ActionValidationError::ClusterCapExceeded {
            count: 8,
            max: 7,
            ..
        })
    ));

    // Both `--session foo` and `--session=foo` global flag forms validate cleanly,
    // along with `--registries-root` and `--session-token-file` parity with main.rs.
    for cmd in [
        "frob --session=sess-1 --json doctor",
        "frob --registries-root registries --json doctor",
        "frob --registries-root=registries --session-token-file=tok.txt --json doctor",
    ] {
        let ok = validate_action_command(&ActionSpec {
            command: cmd.to_owned(),
            availability: None,
            required_feature: None,
        })
        .unwrap_or_else(|e| panic!("global flag form `{cmd}` must validate: {e:?}"));
        assert_eq!(ok, "doctor");
    }

    // Empty or missing values for value-bearing global flags fail closed cleanly.
    for bad in [
        "frob --session= --json doctor",
        "frob --registries-root= --json doctor",
        "frob --session-token-file --json doctor",
    ] {
        let err = validate_action_command(&ActionSpec {
            command: bad.to_owned(),
            availability: None,
            required_feature: None,
        });
        assert!(
            matches!(err, Err(ActionValidationError::InvalidArguments { .. })),
            "malformed global flag `{bad}` must fail closed: {err:?}"
        );
    }
}
