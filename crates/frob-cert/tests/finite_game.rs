//! Independent docking witnesses and adversarial checks for the fixed-design game.
//!
//! Rejection of a candidate policy is not an exclusion certificate. The grid's
//! expected labels come from the independent integer boundary in BD-129; this
//! suite asks whether the supplied maximizing-probe witnesses are accepted.

use std::fs;
use std::process::Command;
use std::time::{SystemTime, UNIX_EPOCH};

use frob_cert::blake3;
use frob_cert::json::{JsonValue, parse_canonical, serialize_canonical};
use frob_cert::kinds::finite_game::{
    COMMAND_BOUND_INTERVAL_CHART, READING_ERROR_INTERVAL_CHART, recompute_game,
};
use frob_cert::kinds::registry::{KindStatus, lookup};
use frob_cert::kinds::rules::RuleId;
use frob_cert::limits::{COMPILED_LIMITS, Limits};
use frob_cert::schema::bundle_leaf_digest;
use frob_cert::{AuditReport, Verdict, audit_bytes, audit_bytes_with_query};

const SCHEMA: &str = "frob.cert.payload.finite-game/1";
const PROFILE: &str = "three-tick-docking";
const QUANTIFIERS: [&str; 3] = [
    "exists_causal_policy_per_design",
    "forall_admitted_worlds",
    "forall_admitted_executions",
];
const EQUATIONS: [&str; 6] = [
    "v[k+1] = v[k] + gain*u[k]",
    "x[k+1] = x[k] + v[k] + gain*u[k]/2",
    "reading = v[1] + error",
    "abs(u[k]) <= command_bound",
    "x[3] == 1",
    "v[3] == 0",
];

fn s(value: &str) -> JsonValue {
    JsonValue::Str(value.to_owned())
}

fn arr(values: impl IntoIterator<Item = JsonValue>) -> JsonValue {
    JsonValue::Arr(values.into_iter().collect())
}

fn obj(entries: Vec<(&str, JsonValue)>) -> JsonValue {
    JsonValue::Obj(
        entries
            .into_iter()
            .map(|(k, v)| (k.to_owned(), v))
            .collect(),
    )
}

fn field<'a>(value: &'a mut JsonValue, key: &str) -> &'a mut JsonValue {
    let JsonValue::Obj(entries) = value else {
        panic!("object expected")
    };
    &mut entries.iter_mut().find(|(k, _)| k == key).expect("field").1
}

fn at<'a>(value: &'a JsonValue, keys: &[&str]) -> &'a JsonValue {
    keys.iter()
        .fold(value, |value, key| value.get(key).expect(key))
}

fn set(value: &mut JsonValue, key: &str, replacement: JsonValue) {
    let JsonValue::Obj(entries) = value else {
        panic!("object expected")
    };
    if let Some((_, value)) = entries.iter_mut().find(|(k, _)| k == key) {
        *value = replacement;
    } else {
        entries.push((key.to_owned(), replacement));
    }
}

fn payload(value: &mut JsonValue) -> &mut JsonValue {
    field(field(value, "proof"), "payload")
}

fn game(value: &mut JsonValue) -> &mut JsonValue {
    field(payload(value), "game")
}

fn policy(value: &mut JsonValue) -> &mut JsonValue {
    field(payload(value), "policy")
}

// Only the bounded test-grid integers pass through this helper. Neither the
// checker's Rational nor its replay code chooses witnesses or expected labels.
fn ratio(num: i64, den: i64) -> String {
    assert!(den > 0);
    let (mut a, mut b) = (num.unsigned_abs(), den as u64);
    while b != 0 {
        (a, b) = (b, a % b);
    }
    let divisor = i64::try_from(a).unwrap();
    let (num, den) = (num / divisor, den / divisor);
    if den == 1 {
        num.to_string()
    } else {
        format!("{num}/{den}")
    }
}

fn policy_table(probe: &str, threshold: &str, le: [&str; 2], gt: [&str; 2]) -> JsonValue {
    obj(vec![
        ("probe", s(probe)),
        ("threshold", s(threshold)),
        ("without_packet", arr([s("0"), s("0")])),
        ("reading_le", arr(le.map(s))),
        ("reading_gt", arr(gt.map(s))),
    ])
}

fn query_of(value: &JsonValue) -> JsonValue {
    parse_canonical(
        at(value, &["query", "bytes"]).as_str().unwrap().as_bytes(),
        &COMPILED_LIMITS,
    )
    .unwrap()
}

fn set_query(bundle: &mut JsonValue, query: JsonValue) {
    let policy_hash =
        blake3::hash_hex(serialize_canonical(query.get("policy_class").unwrap()).as_bytes());
    set(field(bundle, "plant"), "policy_class", s(&policy_hash));
    let bytes = serialize_canonical(&query);
    set(
        bundle,
        "query",
        obj(vec![
            ("bytes", s(&bytes)),
            ("blake3", s(&blake3::hash_hex(bytes.as_bytes()))),
        ]),
    );
}

fn refresh_query(bundle: &mut JsonValue) {
    let p = at(bundle, &["proof", "payload"]);
    let statement = obj(vec![
        ("schema", p.get("schema").unwrap().clone()),
        ("profile", p.get("profile").unwrap().clone()),
        ("game", p.get("game").unwrap().clone()),
    ]);
    let query = obj(vec![
        ("schema", s("frob.mission.query/1")),
        ("model", at(bundle, &["plant", "model"]).clone()),
        ("assumptions", arr([])),
        ("domain", bundle.get("domain").unwrap().clone()),
        (
            "policy_class",
            obj(vec![
                ("kind", s("causal")),
                ("indexing", s("nominal-design")),
                ("decision_makers", JsonValue::Int(1)),
                ("randomization", s("none")),
            ]),
        ),
        ("quantifiers", arr(QUANTIFIERS.map(s))),
        ("statement", statement),
    ]);
    set_query(bundle, query);
}

fn bundle(
    command_bound: &str,
    reading_error: &str,
    arrival: &str,
    gains: &[&str],
    policy: JsonValue,
) -> JsonValue {
    let game = obj(vec![
        ("gain_support", arr(gains.iter().map(|gain| s(gain)))),
        ("gain_persistence", s("fixed-per-execution")),
        ("command_bound", s(command_bound)),
        ("reading_error", s(reading_error)),
        ("packet_sample_time", s("1")),
        ("packet_arrival_time", s(arrival)),
        ("initial_position", s("0")),
        ("initial_velocity", s("0")),
        ("terminal_position", s("1")),
        ("terminal_velocity", s("0")),
        ("terminal_comparator", s("==")),
    ]);
    let mut out = obj(vec![
        ("schema", s("frob.cert/1")),
        ("assumptions", arr([])),
        (
            "authorization",
            obj(vec![
                ("execution_authorized", JsonValue::Bool(false)),
                ("hardware_safety_signoff", JsonValue::Bool(false)),
                ("sim_to_real_certified", JsonValue::Bool(false)),
            ]),
        ),
        (
            "checker",
            obj(vec![("name", s("frob-verify")), ("build", s("0.0.1"))]),
        ),
        (
            "claim",
            obj(vec![
                ("kind", s("family-inclusion")),
                ("class", s("Certified")),
                ("horizon", s("three-unit-ticks")),
                ("quantifiers", arr(QUANTIFIERS.map(s))),
            ]),
        ),
        (
            "definitions",
            obj(vec![
                ("units", s("SI")),
                ("frame", s("docking rail 1D, +x toward dock")),
                ("clocks", arr([s("docking-clock")])),
                ("ports_ordered", arr([s("actuator")])),
            ]),
        ),
        (
            "domain",
            obj(vec![
                ("chart", s("fixed three-tick docking design")),
                (
                    "cell",
                    obj(vec![
                        ("lo", arr([s("0"), s("1")])),
                        ("hi", arr([s("0"), s("1")])),
                        (
                            "closed",
                            arr([JsonValue::Bool(true), JsonValue::Bool(true)]),
                        ),
                    ]),
                ),
            ]),
        ),
        ("expected_verdict", s("accept")),
        (
            "lineage",
            obj(vec![("alpha_spend", arr([])), ("merkle_root", s(""))]),
        ),
        (
            "plant",
            obj(vec![
                ("model", s("docking:independent-three-tick-fixture")),
                ("policy_class", s("")),
            ]),
        ),
        (
            "proof",
            obj(vec![
                ("kind", s("finite-game")),
                ("version", JsonValue::Int(1)),
                (
                    "payload",
                    obj(vec![
                        ("schema", s(SCHEMA)),
                        ("profile", s(PROFILE)),
                        ("game", game),
                        ("policy", policy),
                    ]),
                ),
                ("primitive_equations", arr(EQUATIONS.map(s))),
            ]),
        ),
        (
            "review",
            obj(vec![("equations_reviewed", JsonValue::Bool(false))]),
        ),
    ]);
    refresh_query(&mut out);
    out
}

fn good() -> JsonValue {
    bundle(
        "3/4",
        "1/4",
        "1",
        &["1", "2"],
        policy_table("5/8", "7/8", ["-1/4", "-3/8"], ["-3/4", "1/8"]),
    )
}

fn grid_candidate(i: i64, j: i64, arrival: &str) -> JsonValue {
    // U=(16+i)/32, epsilon=j/64, p=(U+1/2)/2=(32+i)/64.
    // Eliminating v3=0 and x3=1 gives the following exact continuations.
    bundle(
        &ratio(16 + i, 32),
        &ratio(j, 64),
        arrival,
        &["1", "2"],
        policy_table(
            &ratio(32 + i, 64),
            &ratio(32 + i + j, 64),
            [&ratio(-i, 32), &ratio(i - 32, 64)],
            [&ratio(-16 - i, 32), &ratio(i, 64)],
        ),
    )
}

fn seal(bundle: &mut JsonValue) -> Vec<u8> {
    set(field(bundle, "lineage"), "merkle_root", s(""));
    let digest = bundle_leaf_digest(bundle).unwrap();
    let hash: String = digest.iter().map(|byte| format!("{byte:02x}")).collect();
    set(field(bundle, "lineage"), "merkle_root", s(&hash));
    serialize_canonical(bundle).into_bytes()
}

fn accepted(mut bundle: JsonValue) -> AuditReport {
    let report = audit_bytes(&seal(&mut bundle));
    assert!(report.verdict.is_accept(), "{:?}", report.verdict);
    report
}

fn rejected(mut bundle: JsonValue, expected: Option<RuleId>) -> AuditReport {
    let report = audit_bytes(&seal(&mut bundle));
    match &report.verdict {
        Verdict::Reject { rule, .. } => {
            if let Some(expected) = expected {
                assert_eq!(*rule, expected.as_str(), "{:?}", report.verdict);
            }
        }
        other => panic!("expected candidate rejection, got {other:?}"),
    }
    report
}

#[test]
fn known_witnesses_replay_exact_terminal_states_and_error_vertices() {
    assert_eq!(lookup("finite-game").unwrap().status(), KindStatus::Enabled);
    let report = accepted(good());
    assert_eq!(report.equations_reviewed, Some(false));
    let values = report.recomputed_values.as_ref().unwrap();
    assert_eq!(values.get("worlds").and_then(JsonValue::as_i64), Some(2));
    assert_eq!(
        values.get("reachable_branches").and_then(JsonValue::as_i64),
        Some(2)
    );
    let vertices = values.get("error_vertices").unwrap().as_arr().unwrap();
    assert_eq!(vertices.len(), 4);
    let expected = [
        ("1", "-1/4", "3/8", ["5/8", "-1/4", "-3/8"]),
        ("1", "1/4", "7/8", ["5/8", "-1/4", "-3/8"]),
        ("2", "-1/4", "1", ["5/8", "-3/4", "1/8"]),
        ("2", "1/4", "3/2", ["5/8", "-3/4", "1/8"]),
    ];
    for (row, (gain, error, reading, commands)) in vertices.iter().zip(expected) {
        for (key, expected) in [
            ("gain", gain),
            ("error", error),
            ("reading", reading),
            ("position", "1"),
            ("velocity", "0"),
        ] {
            assert_eq!(
                row.get(key).and_then(JsonValue::as_str),
                Some(expected),
                "{key}"
            );
        }
        assert_eq!(row.get("commands"), Some(&arr(commands.map(s))));
    }
    accepted(bundle(
        "3/4",
        "0",
        "1",
        &["1", "2"],
        policy_table("1/4", "1/4", ["1/2", "-3/4"], ["0", "-1/4"]),
    ));
    // Support ordering names worlds; it must not secretly change the dynamics.
    let mut swapped = good();
    set(game(&mut swapped), "gain_support", arr([s("2"), s("1")]));
    refresh_query(&mut swapped);
    accepted(swapped);
}

#[test]
fn packet_at_decision_is_available_but_late_packets_cannot_choose_past_commands() {
    accepted(good()); // Delivery at exactly t=1 precedes decision 1.
    for arrival in ["1025/1024", "2", "2049/1024", "3"] {
        let mut candidate = good();
        set(game(&mut candidate), "packet_arrival_time", s(arrival));
        // Even the continuation that docks gain 1 cannot dock gain 2 when the
        // required second command was committed before the packet arrived.
        set(
            policy(&mut candidate),
            "without_packet",
            arr([s("-1/4"), s("-3/8")]),
        );
        refresh_query(&mut candidate);
        rejected(candidate, Some(RuleId::FiniteGameCheckFailed));
    }
    let mut before_sample = good();
    set(game(&mut before_sample), "packet_arrival_time", s("1/2"));
    refresh_query(&mut before_sample);
    rejected(before_sample, None);
}

#[test]
fn closed_reading_intervals_and_strict_threshold_branching_are_replayed() {
    let single = |threshold: &str, le: [&str; 2], gt: [&str; 2]| {
        bundle(
            "3/4",
            "1/4",
            "1",
            &["1"],
            policy_table("5/8", threshold, le, gt),
        )
    };
    let commands = ["-1/4", "-3/8"];
    let report = accepted(single("1/2", commands, commands));
    assert_eq!(
        at(
            report.recomputed_values.as_ref().unwrap(),
            &["reachable_branches"]
        )
        .as_i64(),
        Some(2),
    );
    // The whole reading interval is [3/8,7/8]. Equality selects <=, so the >
    // continuation is unreachable at the upper endpoint and becomes reachable
    // after moving the threshold inward by 1/64.
    accepted(single("7/8", commands, ["0", "0"]));
    rejected(
        single("55/64", commands, ["0", "0"]),
        Some(RuleId::FiniteGameCheckFailed),
    );
    // The closed lower endpoint also matters: exactly 3/8 can take the <= arm.
    rejected(
        single("3/8", ["0", "0"], commands),
        Some(RuleId::FiniteGameCheckFailed),
    );
    accepted(single("23/64", ["0", "0"], commands));
    // With this one-threshold grammar, endpoints cover every reachable branch.
    // An extra middle arm is not a supported way to hide an interior failure.
    for key in ["reading_middle", "per_world", "error_vertices"] {
        let mut candidate = good();
        set(policy(&mut candidate), key, arr([s("0"), s("0")]));
        rejected(candidate, None);
    }
}

#[test]
fn exact_equality_reading_cannot_receive_two_different_commands() {
    // At p=5/8 and epsilon=5/16, p+epsilon=2*p-epsilon=15/16.
    for threshold in ["59/64", "15/16", "61/64"] {
        rejected(
            bundle(
                "3/4",
                "5/16",
                "1",
                &["1", "2"],
                policy_table("5/8", threshold, ["-1/4", "-3/8"], ["-3/4", "1/8"]),
            ),
            Some(RuleId::FiniteGameCheckFailed),
        );
    }
    // A fully overlapped reading interval must also fail; it is not sufficient
    // to list only the convenient errors or label branches with hidden gains.
    let mut overlap = good();
    set(game(&mut overlap), "reading_error", s("1/2"));
    set(policy(&mut overlap), "threshold", s("1"));
    refresh_query(&mut overlap);
    rejected(overlap, Some(RuleId::FiniteGameCheckFailed));
}

#[test]
fn all_561_candidate_labels_match_an_independent_integer_oracle() {
    let (mut accepted_count, mut rejected_count, mut boundary_count, mut late_count) = (0, 0, 0, 0);
    for i in 0..=16_i64 {
        for j in 0..=32_i64 {
            let expected = 2 * j < 32 + i;
            let mut candidate = grid_candidate(i, j, "1");
            let report = audit_bytes(&seal(&mut candidate));
            assert_eq!(
                report.verdict.is_accept(),
                expected,
                "cell ({i},{j}): {:?}",
                report.verdict
            );
            if expected {
                accepted_count += 1;
            } else {
                assert!(report.verdict.is_reject());
                rejected_count += 1;
                if 2 * j == 32 + i {
                    boundary_count += 1;
                }
            }
            // This checks rejection of 561 noncausal candidate witnesses. It
            // does not claim these rejections constitute an alias-pair proof.
            rejected(
                grid_candidate(i, j, "2049/1024"),
                Some(RuleId::FiniteGameCheckFailed),
            );
            late_count += 1;
        }
    }
    assert_eq!(
        (accepted_count, rejected_count, boundary_count, late_count),
        (344, 217, 9, 561)
    );
}

#[test]
fn hidden_gain_amendment_invalidates_the_old_policy_even_after_resealing() {
    let mut nominal = grid_candidate(8, 1, "1"); // U=3/4, epsilon=1/64.
    accepted(nominal.clone());
    set(
        game(&mut nominal),
        "gain_support",
        arr([s("1"), s("33/32"), s("2")]),
    );
    rejected(nominal.clone(), Some(RuleId::QueryMismatch));
    refresh_query(&mut nominal);
    rejected(nominal, Some(RuleId::FiniteGameCheckFailed));
    // The shared reading (65/64)*p is within both closed error intervals:
    // p=5/8 gives offsets +/-5/512, smaller than epsilon=8/512.
}

#[test]
fn false_terminal_commands_and_weakened_bounds_are_not_hash_evidence() {
    let mut terminal_miss = good();
    set(
        policy(&mut terminal_miss),
        "reading_le",
        arr([s("-1/4"), s("-1/4")]),
    );
    rejected(terminal_miss, Some(RuleId::FiniteGameCheckFailed));
    let mut swapped = good();
    set(
        policy(&mut swapped),
        "reading_le",
        arr([s("-3/4"), s("1/8")]),
    );
    set(
        policy(&mut swapped),
        "reading_gt",
        arr([s("-1/4"), s("-3/8")]),
    );
    rejected(swapped, Some(RuleId::FiniteGameCheckFailed));
    let mut bounds = good();
    set(game(&mut bounds), "command_bound", s("1/2"));
    rejected(bounds.clone(), Some(RuleId::QueryMismatch));
    refresh_query(&mut bounds);
    let report = rejected(bounds, Some(RuleId::FiniteGameCheckFailed));
    let Verdict::Reject { path, .. } = report.verdict else {
        unreachable!()
    };
    assert!(
        path.ends_with("probe"),
        "first bound violation must be u0: {path}"
    );
}

#[test]
fn complete_query_support_schedule_and_fixed_mission_metadata_are_bound() {
    for (key, value) in [
        ("reading_error", "1/8"),
        ("packet_arrival_time", "2"),
        ("terminal_position", "2"),
    ] {
        let mut candidate = good();
        set(game(&mut candidate), key, s(value));
        rejected(candidate, Some(RuleId::QueryMismatch));
    }
    for (key, value) in [
        ("gain_persistence", "per-tick"),
        ("terminal_comparator", "<="),
        ("terminal_position", "2"),
        ("terminal_velocity", "1"),
        ("initial_position", "1"),
        ("initial_velocity", "1"),
        ("packet_sample_time", "0"),
    ] {
        let mut candidate = good();
        set(game(&mut candidate), key, s(value));
        refresh_query(&mut candidate);
        rejected(candidate, Some(RuleId::KindOutOfScope));
    }
    for key in [
        "reading_error_unit",
        "hidden_observation",
        "target_tolerance",
    ] {
        let mut candidate = good();
        set(game(&mut candidate), key, s("unverified"));
        refresh_query(&mut candidate);
        rejected(candidate, None);
    }
    let mut candidate = good();
    let mut query = query_of(&candidate);
    set(field(&mut query, "policy_class"), "kind", s("clairvoyant"));
    set_query(&mut candidate, query);
    rejected(candidate, None);
    let mut candidate = good();
    let mut query = query_of(&candidate);
    set(
        &mut query,
        "quantifiers",
        arr(QUANTIFIERS.into_iter().rev().map(s)),
    );
    set_query(&mut candidate, query);
    rejected(candidate, Some(RuleId::QueryPrefix));
    let mut candidate = good();
    let bytes = seal(&mut candidate);
    let mut offered = query_of(&candidate);
    set(
        field(field(&mut offered, "statement"), "game"),
        "reading_error",
        s("0"),
    );
    let offered = serialize_canonical(&offered);
    let report = audit_bytes_with_query(&bytes, Some(offered.as_bytes()), COMPILED_LIMITS, false);
    assert!(
        matches!(
            report.verdict,
            Verdict::Reject {
                rule: "query.mismatch",
                ..
            }
        ),
        "{:?}",
        report.verdict
    );
}

#[test]
fn unsupported_proof_metadata_domains_and_authority_claims_fail_closed() {
    for key in [
        "receipt",
        "equations_dag",
        "side_conditions",
        "required_side_conditions",
    ] {
        let mut candidate = good();
        set(
            field(&mut candidate, "proof"),
            key,
            obj(vec![("invented", s("unverified"))]),
        );
        rejected(candidate, None);
    }
    let mut candidate = good();
    set(
        field(&mut candidate, "proof"),
        "primitive_equations",
        arr([s("x[3] == 2")]),
    );
    rejected(candidate, Some(RuleId::SideConditionRejected));
    let mut candidate = good();
    set(
        field(field(&mut candidate, "domain"), "cell"),
        "hi",
        arr([s("1"), s("1")]),
    );
    refresh_query(&mut candidate);
    rejected(candidate, None);
    let mut candidate = good();
    set(
        field(field(&mut candidate, "domain"), "cell"),
        "closed",
        arr([JsonValue::Bool(false), JsonValue::Bool(true)]),
    );
    refresh_query(&mut candidate);
    rejected(candidate, None);
    for key in ["origin", "handedness", "sign_convention"] {
        let mut candidate = good();
        set(field(&mut candidate, "definitions"), key, s("invented"));
        rejected(candidate, None);
    }
    let mut candidate = good();
    set(
        field(&mut candidate, "claim"),
        "kind",
        s("family-exclusion"),
    );
    rejected(candidate, Some(RuleId::KindOutOfScope));
    let mut candidate = good();
    set(field(&mut candidate, "claim"), "class", s("Proved"));
    rejected(candidate, Some(RuleId::ClassAboveKindCap));
    let mut candidate = good();
    set(
        field(&mut candidate, "authorization"),
        "execution_authorized",
        JsonValue::Bool(true),
    );
    rejected(candidate, Some(RuleId::FlagsTrue));
}

#[test]
fn malformed_rationals_and_invalid_finite_support_never_become_evidence() {
    for bad in ["2/4", "1/-2", "01", "-0", "0/2", "1/1"] {
        let mut candidate = good();
        set(game(&mut candidate), "reading_error", s(bad));
        refresh_query(&mut candidate);
        rejected(candidate, Some(RuleId::NumRationalForm));
    }
    for support in [
        arr([]),
        arr([s("1"), s("1")]),
        arr([s("0")]),
        arr([s("-1")]),
    ] {
        let mut candidate = good();
        set(game(&mut candidate), "gain_support", support);
        refresh_query(&mut candidate);
        rejected(candidate, None);
    }
    let mut candidate = good();
    set(policy(&mut candidate), "reading_gt", arr([s("-3/4")]));
    rejected(candidate, None);
    let mut candidate = good();
    set(game(&mut candidate), "reading_error", s("-1/4"));
    refresh_query(&mut candidate);
    rejected(candidate, None);
}

#[test]
fn legacy_docking_schema_fixture_is_not_an_audited_winning_policy() {
    let bytes = include_bytes!("golden/docking_open_threshold.frobcert");
    let bytes = bytes.strip_suffix(b"\n").unwrap_or(bytes);
    let value = parse_canonical(bytes, &COMPILED_LIMITS).unwrap();
    assert_eq!(serialize_canonical(&value).as_bytes(), bytes);
    // Keep the legacy generic-schema specimen intact. Its old summary payload
    // is not a complete game or a causal policy witness for the new checker.
    let report = audit_bytes(bytes);
    assert!(
        matches!(
            report.verdict,
            Verdict::Reject {
                rule: "schema.unknown-field",
                ..
            }
        ),
        "{:?}",
        report.verdict
    );
}

#[test]
fn caller_numeric_intermediate_and_total_work_limits_are_enforced() {
    let value = good();
    let p = at(&value, &["proof", "payload"]);
    for limits in [
        Limits {
            max_bigint_bits: 4,
            ..COMPILED_LIMITS
        },
        Limits {
            max_numeric_entries: 2,
            ..COMPILED_LIMITS
        },
    ] {
        assert_eq!(
            recompute_game(p, &limits).unwrap_err().rule,
            RuleId::LimitsExceeded
        );
    }
    let mut intermediate = good();
    // Every input component fits eight bits; gain*probe=635/8 needs ten.
    set(game(&mut intermediate), "gain_support", arr([s("127")]));
    let limits = Limits {
        max_bigint_bits: 8,
        ..COMPILED_LIMITS
    };
    assert_eq!(
        recompute_game(at(&intermediate, &["proof", "payload"]), &limits)
            .unwrap_err()
            .rule,
        RuleId::LimitsExceeded
    );
    let mut work = good();
    // This integer is below the compiled bit cap but exceeds the conservative
    // exact-work budget before a terminal predicate could be trusted.
    set(game(&mut work), "gain_support", arr([s(&"1".repeat(600))]));
    let error = recompute_game(at(&work, &["proof", "payload"]), &COMPILED_LIMITS).unwrap_err();
    assert_eq!(error.rule, RuleId::LimitsExceeded);
    assert!(error.message.contains("work"), "{}", error.message);
    let mut oversized = good();
    set(
        game(&mut oversized),
        "gain_support",
        arr((1..=65).map(|gain| s(&gain.to_string()))),
    );
    refresh_query(&mut oversized);
    rejected(oversized, Some(RuleId::LimitsExceeded));
    let mut ingress = good();
    set(game(&mut ingress), "reading_error", s(&"1".repeat(5001)));
    refresh_query(&mut ingress);
    rejected(ingress, Some(RuleId::LimitsExceeded));
    let mut value = good();
    let bytes = seal(&mut value);
    let limits = Limits {
        max_file_bytes: bytes.len() - 1,
        ..COMPILED_LIMITS
    };
    let report = audit_bytes_with_query(&bytes, None, limits, false);
    assert!(matches!(
        report.verdict,
        Verdict::Reject {
            rule: "limits.exceeded",
            ..
        }
    ));
}

#[test]
fn standalone_auditor_checks_real_files_offline_and_preserves_canonical_bytes() {
    let suffix = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let directory =
        std::env::temp_dir().join(format!("frob-finite-game-{}-{suffix}", std::process::id()));
    fs::create_dir_all(&directory).unwrap();
    let mut document = good();
    let bytes = seal(&mut document);
    let input = directory.join("docking.frobcert");
    let query_path = directory.join("query.json");
    let roundtrip = directory.join("roundtrip.frobcert");
    fs::write(&input, &bytes).unwrap();
    fs::write(
        &query_path,
        at(&document, &["query", "bytes"]).as_str().unwrap(),
    )
    .unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_frob-verify"))
        .env_clear()
        .current_dir(&directory)
        .arg("--json")
        .arg("--query")
        .arg(&query_path)
        .arg("--reserialize")
        .arg(&roundtrip)
        .arg(&input)
        .output()
        .unwrap();
    assert_eq!(
        output.status.code(),
        Some(0),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let report = parse_canonical(
        output
            .stdout
            .strip_suffix(b"\n")
            .expect("JSON report newline"),
        &COMPILED_LIMITS,
    )
    .unwrap();
    let row = &report.get("reports").unwrap().as_arr().unwrap()[0];
    assert_eq!(
        row.get("verdict").and_then(JsonValue::as_str),
        Some("accept")
    );
    assert_eq!(
        row.get("class").and_then(JsonValue::as_str),
        Some("Certified")
    );
    assert_eq!(
        row.get("blake3").and_then(JsonValue::as_str),
        Some(blake3::hash_hex(&bytes).as_str())
    );
    assert_eq!(fs::read(&roundtrip).unwrap(), bytes);
    set(
        policy(&mut document),
        "reading_le",
        arr([s("-1/4"), s("-1/4")]),
    );
    fs::write(&input, seal(&mut document)).unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_frob-verify"))
        .env_clear()
        .current_dir(&directory)
        .arg("--json")
        .arg("--query")
        .arg(&query_path)
        .arg(&input)
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(3));
    let report =
        parse_canonical(output.stdout.strip_suffix(b"\n").unwrap(), &COMPILED_LIMITS).unwrap();
    let row = &report.get("reports").unwrap().as_arr().unwrap()[0];
    assert_eq!(
        row.get("rule").and_then(JsonValue::as_str),
        Some("finite-game.check-failed")
    );
    assert_eq!(
        row.get("refusal").and_then(JsonValue::as_str),
        Some("FROB-REF-829")
    );
    // The same mathematical witness cannot be offered for a changed query.
    fs::write(&input, &bytes).unwrap();
    let mut offered = query_of(&document);
    set(
        field(field(&mut offered, "statement"), "game"),
        "reading_error",
        s("0"),
    );
    fs::write(&query_path, serialize_canonical(&offered)).unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_frob-verify"))
        .env_clear()
        .current_dir(&directory)
        .arg("--json")
        .arg("--query")
        .arg(&query_path)
        .arg(&input)
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(3));
    let report =
        parse_canonical(output.stdout.strip_suffix(b"\n").unwrap(), &COMPILED_LIMITS).unwrap();
    let row = &report.get("reports").unwrap().as_arr().unwrap()[0];
    assert_eq!(
        row.get("rule").and_then(JsonValue::as_str),
        Some("query.mismatch")
    );
    assert_eq!(
        row.get("refusal").and_then(JsonValue::as_str),
        Some("FROB-REF-826")
    );
}

fn set_interval_domain(
    document: &mut JsonValue,
    chart: &str,
    lo: [&str; 2],
    hi: [&str; 2],
    closed: [bool; 2],
) {
    set(
        document,
        "domain",
        obj(vec![
            ("chart", s(chart)),
            (
                "cell",
                obj(vec![
                    ("lo", arr([s(lo[0]), s(lo[1])])),
                    ("hi", arr([s(hi[0]), s(hi[1])])),
                    (
                        "closed",
                        arr([JsonValue::Bool(closed[0]), JsonValue::Bool(closed[1])]),
                    ),
                ]),
            ),
        ]),
    );
    refresh_query(document);
}

#[test]
fn finite_game_interval_domains_verify_endpoints_and_reject_midpoint_extrapolation() {
    // 1. Open-upper reading_error [0, 5/16) for {1, 2}, U = 3/4:
    // uniform policy p = 5/8, T = 15/16 is accepted with uniform margin infimum 0 (not midpoint 5/16).
    let mut uniform_open = bundle(
        "3/4",
        "5/32",
        "1",
        &["1", "2"],
        policy_table("5/8", "15/16", ["-1/4", "-3/8"], ["-3/4", "1/8"]),
    );
    set_interval_domain(
        &mut uniform_open,
        READING_ERROR_INTERVAL_CHART,
        ["0", "1"],
        ["5", "16"],
        [true, false],
    );
    let rep = accepted(uniform_open.clone());
    let rec = rep.recomputed_values.unwrap();
    assert_eq!(
        rec.get("domain_parameter").and_then(JsonValue::as_str),
        Some("reading_error")
    );
    assert_eq!(rec.get("domain_lo").and_then(JsonValue::as_str), Some("0"));
    assert_eq!(
        rec.get("domain_hi").and_then(JsonValue::as_str),
        Some("5/16")
    );
    assert_eq!(
        rec.get("domain_closed"),
        Some(&arr([JsonValue::Bool(true), JsonValue::Bool(false)]))
    );
    assert_eq!(
        rec.get("max_policy_command").and_then(JsonValue::as_str),
        Some("3/4")
    );
    assert_eq!(
        rec.get("uniform_separation_margin_inf")
            .and_then(JsonValue::as_str),
        Some("0")
    );

    // Closed [0, 5/16] MUST reject (at eps = 5/16 both worlds reach reading 15/16).
    let mut uniform_closed = uniform_open.clone();
    set_interval_domain(
        &mut uniform_closed,
        READING_ERROR_INTERVAL_CHART,
        ["0", "1"],
        ["5", "16"],
        [true, true],
    );
    rejected(uniform_closed, Some(RuleId::FiniteGameCheckFailed));

    // Shifting threshold away from 15/16 on [0, 5/16) MUST reject at the open limit.
    for bad_t in ["31/32", "29/32"] {
        let mut shifted = uniform_open.clone();
        set(policy(&mut shifted), "threshold", s(bad_t));
        refresh_query(&mut shifted);
        rejected(shifted, Some(RuleId::FiniteGameCheckFailed));
    }

    // Representative reading_error outside the open upper endpoint MUST reject.
    let mut rep_out = uniform_open.clone();
    set(game(&mut rep_out), "reading_error", s("5/16"));
    refresh_query(&mut rep_out);
    rejected(rep_out, Some(RuleId::FiniteGameCheckFailed));

    // 2. Regression for probe = 1/2, threshold = 3/4 on {1, 2}, U = 3/4:
    // valid at midpoint eps = 5/32, INVALID on [0, 5/16) and closed [0, 1/4], VALID on open [0, 1/4).
    let midpoint_fixed = bundle(
        "3/4",
        "5/32",
        "1",
        &["1", "2"],
        policy_table("1/2", "3/4", ["0", "-1/2"], ["-1/2", "0"]),
    );
    accepted(midpoint_fixed.clone());

    let mut mid_on_5_16 = midpoint_fixed.clone();
    set_interval_domain(
        &mut mid_on_5_16,
        READING_ERROR_INTERVAL_CHART,
        ["0", "1"],
        ["5", "16"],
        [true, false],
    );
    rejected(mid_on_5_16, Some(RuleId::FiniteGameCheckFailed));

    let mut mid_on_1_4_closed = bundle(
        "3/4",
        "1/8",
        "1",
        &["1", "2"],
        policy_table("1/2", "3/4", ["0", "-1/2"], ["-1/2", "0"]),
    );
    set_interval_domain(
        &mut mid_on_1_4_closed,
        READING_ERROR_INTERVAL_CHART,
        ["0", "1"],
        ["1", "4"],
        [true, true],
    );
    rejected(mid_on_1_4_closed, Some(RuleId::FiniteGameCheckFailed));

    let mut mid_on_1_4_open = bundle(
        "3/4",
        "1/8",
        "1",
        &["1", "2"],
        policy_table("1/2", "3/4", ["0", "-1/2"], ["-1/2", "0"]),
    );
    set_interval_domain(
        &mut mid_on_1_4_open,
        READING_ERROR_INTERVAL_CHART,
        ["0", "1"],
        ["1", "4"],
        [true, false],
    );
    let rep_mid_open = accepted(mid_on_1_4_open);
    let rec_mid_open = rep_mid_open.recomputed_values.unwrap();
    assert_eq!(
        rec_mid_open
            .get("uniform_separation_margin_inf")
            .and_then(JsonValue::as_str),
        Some("0")
    );
    assert_eq!(
        rec_mid_open
            .get("max_policy_command")
            .and_then(JsonValue::as_str),
        Some("1/2")
    );

    // 3. Command_bound intervals: uniform policy must satisfy |u_k| <= domain.lo even when !lo_closed.
    let mut u_2_3 = bundle(
        "2/3",
        "0",
        "1",
        &["3/4", "1"],
        policy_table("2/3", "7/12", ["0", "-2/3"], ["-1/3", "-1/3"]),
    );
    set_interval_domain(
        &mut u_2_3,
        COMMAND_BOUND_INTERVAL_CHART,
        ["2", "3"],
        ["3", "4"],
        [true, true],
    );
    let rep_u = accepted(u_2_3.clone());
    let rec_u = rep_u.recomputed_values.unwrap();
    assert_eq!(
        rec_u.get("domain_parameter").and_then(JsonValue::as_str),
        Some("command_bound")
    );
    assert_eq!(
        rec_u.get("max_policy_command").and_then(JsonValue::as_str),
        Some("2/3")
    );
    assert_eq!(
        rec_u
            .get("uniform_separation_margin_inf")
            .and_then(JsonValue::as_str),
        Some("1/6")
    );

    // Extending lower bound below 2/3 rejects because |u| = 2/3 > 1/2.
    let mut u_too_wide = u_2_3;
    set_interval_domain(
        &mut u_too_wide,
        COMMAND_BOUND_INTERVAL_CHART,
        ["1", "2"],
        ["3", "4"],
        [true, true],
    );
    rejected(u_too_wide, Some(RuleId::FiniteGameCheckFailed));

    // {1, 2}, eps = 3/10: closed [17/20, 1] accepted, open-lower (7/10, 1] rejected.
    let mut u_17_20 = bundle(
        "17/20",
        "3/10",
        "1",
        &["1", "2"],
        policy_table("27/40", "81/80", ["-7/20", "-13/40"], ["-17/20", "7/40"]),
    );
    set_interval_domain(
        &mut u_17_20,
        COMMAND_BOUND_INTERVAL_CHART,
        ["17", "20"],
        ["1", "1"],
        [true, true],
    );
    let rep_17 = accepted(u_17_20.clone());
    let rec_17 = rep_17.recomputed_values.unwrap();
    assert_eq!(
        rec_17.get("max_policy_command").and_then(JsonValue::as_str),
        Some("17/20")
    );
    assert_eq!(
        rec_17
            .get("uniform_separation_margin_inf")
            .and_then(JsonValue::as_str),
        Some("3/40")
    );

    let mut u_open_lower_forged = u_17_20;
    set_interval_domain(
        &mut u_open_lower_forged,
        COMMAND_BOUND_INTERVAL_CHART,
        ["7", "10"],
        ["1", "1"],
        [false, true],
    );
    rejected(u_open_lower_forged, Some(RuleId::FiniteGameCheckFailed));

    // 4. Offered query domain mismatch, empty/out-of-range intervals, and singleton interval.
    let mut offered = query_of(&uniform_open);
    set(
        field(field(&mut offered, "domain"), "cell"),
        "closed",
        arr([JsonValue::Bool(true), JsonValue::Bool(true)]),
    );
    let bytes = seal(&mut uniform_open);
    let offered_bytes = serialize_canonical(&offered).into_bytes();
    let mismatch = audit_bytes_with_query(&bytes, Some(&offered_bytes), COMPILED_LIMITS, false);
    assert!(matches!(
        mismatch.verdict,
        Verdict::Reject {
            rule: "query.domain",
            ..
        }
    ));

    let mut empty_iv = bundle(
        "3/4",
        "1/4",
        "1",
        &["1"],
        policy_table("1/2", "1/2", ["0", "-1/2"], ["0", "-1/2"]),
    );
    set_interval_domain(
        &mut empty_iv,
        READING_ERROR_INTERVAL_CHART,
        ["1", "4"],
        ["1", "4"],
        [true, false],
    );
    rejected(empty_iv, Some(RuleId::KindOutOfScope));

    let mut single_open = bundle(
        "3/4",
        "1/8",
        "1",
        &["1"],
        policy_table("1/2", "1/2", ["0", "-1/2"], ["0", "-1/2"]),
    );
    set_interval_domain(
        &mut single_open,
        READING_ERROR_INTERVAL_CHART,
        ["0", "1"],
        ["1", "4"],
        [true, false],
    );
    let rep_single = accepted(single_open);
    assert_eq!(
        rep_single
            .recomputed_values
            .unwrap()
            .get("uniform_separation_margin_inf"),
        Some(&JsonValue::Null)
    );
}

#[test]
fn finite_game_offline_interval_partition_small_margins_and_resealed_tamper() {
    let suffix = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let directory = std::env::temp_dir().join(format!(
        "frob-finite-game-interval-{}-{suffix}",
        std::process::id()
    ));
    fs::create_dir_all(&directory).unwrap();

    let run_cli = |name: &str,
                   doc: &mut JsonValue,
                   offered_override: Option<&[u8]>,
                   check_roundtrip: bool|
     -> (Option<i32>, JsonValue) {
        let bytes = seal(doc);
        let input = directory.join(format!("{name}.frobcert"));
        let query_path = directory.join(format!("{name}.query.json"));
        let roundtrip = directory.join(format!("{name}.roundtrip.frobcert"));
        fs::write(&input, &bytes).unwrap();
        let qbytes = offered_override.map(<[u8]>::to_vec).unwrap_or_else(|| {
            at(doc, &["query", "bytes"])
                .as_str()
                .unwrap()
                .as_bytes()
                .to_vec()
        });
        fs::write(&query_path, &qbytes).unwrap();
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_frob-verify"));
        cmd.env_clear()
            .current_dir(&directory)
            .arg("--json")
            .arg("--query")
            .arg(&query_path);
        if check_roundtrip {
            cmd.arg("--reserialize").arg(&roundtrip);
        }
        let output = cmd.arg(&input).output().unwrap();
        let parsed = parse_canonical(
            output
                .stdout
                .strip_suffix(b"\n")
                .expect("JSON report newline"),
            &COMPILED_LIMITS,
        )
        .unwrap();
        let row = parsed.get("reports").unwrap().as_arr().unwrap()[0].clone();
        if check_roundtrip {
            assert_eq!(output.status.code(), Some(0));
            assert_eq!(fs::read(&roundtrip).unwrap(), bytes);
        }
        (output.status.code(), row)
    };

    // 1. Point-only fixed bundle vs genuine interval bundles are unambiguously distinct in
    //    `recomputed_values` (point-only omits `domain_parameter` & `uniform_separation_margin_inf`).
    let mut fixed_doc = good();
    let (code_fixed, row_fixed) = run_cli("fixed-point", &mut fixed_doc, None, true);
    assert_eq!(code_fixed, Some(0));
    let rec_fixed = row_fixed.get("recomputed_values").unwrap();
    assert!(rec_fixed.get("domain_parameter").is_none());
    assert!(rec_fixed.get("uniform_separation_margin_inf").is_none());

    // 2. Positive offline interval verifications (including small positive epsilon margin 1/512
    //    at eps = 319/1024 = 5/16 - 1/1024, open-upper [0, 5/16), and open-lower (2/3, 3/4]).
    let mut small_margin = bundle(
        "3/4",
        "319/1024",
        "1",
        &["1", "2"],
        policy_table("5/8", "15/16", ["-1/4", "-3/8"], ["-3/4", "1/8"]),
    );
    set_interval_domain(
        &mut small_margin,
        READING_ERROR_INTERVAL_CHART,
        ["0", "1"],
        ["319", "1024"],
        [true, true],
    );
    let (_, row_sm) = run_cli("eps-small-margin", &mut small_margin, None, true);
    let rec_sm = row_sm.get("recomputed_values").unwrap();
    assert_eq!(
        rec_sm.get("domain_parameter").and_then(JsonValue::as_str),
        Some("reading_error")
    );
    assert_eq!(
        rec_sm
            .get("uniform_separation_margin_inf")
            .and_then(JsonValue::as_str),
        Some("1/512")
    );

    let mut open_5_16 = bundle(
        "3/4",
        "5/32",
        "1",
        &["1", "2"],
        policy_table("5/8", "15/16", ["-1/4", "-3/8"], ["-3/4", "1/8"]),
    );
    set_interval_domain(
        &mut open_5_16,
        READING_ERROR_INTERVAL_CHART,
        ["0", "1"],
        ["5", "16"],
        [true, false],
    );
    let (_, row_open) = run_cli("eps-open-5-16", &mut open_5_16, None, true);
    assert_eq!(
        row_open
            .get("recomputed_values")
            .unwrap()
            .get("uniform_separation_margin_inf")
            .and_then(JsonValue::as_str),
        Some("0")
    );

    let mut u_open_lo = bundle(
        "17/24",
        "0",
        "1",
        &["3/4", "1"],
        policy_table("2/3", "7/12", ["0", "-2/3"], ["-1/3", "-1/3"]),
    );
    set_interval_domain(
        &mut u_open_lo,
        COMMAND_BOUND_INTERVAL_CHART,
        ["2", "3"],
        ["3", "4"],
        [false, true],
    );
    let (_, row_ulo) = run_cli("u-open-lo-2-3", &mut u_open_lo, None, true);
    assert_eq!(
        row_ulo
            .get("recomputed_values")
            .unwrap()
            .get("max_policy_command")
            .and_then(JsonValue::as_str),
        Some("2/3")
    );

    // 3. Fully re-sealed tamper attacks (refreshed query + blake3 + merkle_root) MUST fail
    //    offline verification with exit code 3 and FROB-REF-829.
    let mut widen_small = open_5_16.clone();
    set_interval_domain(
        &mut widen_small,
        READING_ERROR_INTERVAL_CHART,
        ["0", "1"],
        ["321", "1024"],
        [true, false],
    );
    let mut close_5_16 = open_5_16.clone();
    set_interval_domain(
        &mut close_5_16,
        READING_ERROR_INTERVAL_CHART,
        ["0", "1"],
        ["5", "16"],
        [true, true],
    );
    let mut nudge_t_hi = open_5_16.clone();
    set(policy(&mut nudge_t_hi), "threshold", s("961/1024"));
    refresh_query(&mut nudge_t_hi);
    let mut nudge_t_lo = open_5_16.clone();
    set(policy(&mut nudge_t_lo), "threshold", s("959/1024"));
    refresh_query(&mut nudge_t_lo);
    let mut forged_mid_chart = bundle(
        "3/4",
        "5/32",
        "1",
        &["1", "2"],
        policy_table("1/2", "3/4", ["0", "-1/2"], ["-1/2", "0"]),
    );
    set_interval_domain(
        &mut forged_mid_chart,
        READING_ERROR_INTERVAL_CHART,
        ["0", "1"],
        ["5", "16"],
        [true, false],
    );
    let mut swap_to_u = open_5_16.clone();
    set_interval_domain(
        &mut swap_to_u,
        COMMAND_BOUND_INTERVAL_CHART,
        ["1", "2"],
        ["3", "4"],
        [true, true],
    );
    for (name, mut doc) in [
        ("tamper-widen-1-1024", widen_small),
        ("tamper-close-5-16", close_5_16),
        ("tamper-t-plus-1-1024", nudge_t_hi),
        ("tamper-t-minus-1-1024", nudge_t_lo),
        ("tamper-midpoint-p-half", forged_mid_chart),
        ("tamper-swap-to-u-chart", swap_to_u),
    ] {
        let (code, row) = run_cli(name, &mut doc, None, false);
        assert_eq!(code, Some(3), "{name} should exit 3: {row:?}");
        assert_eq!(
            row.get("rule").and_then(JsonValue::as_str),
            Some("finite-game.check-failed"),
            "{name}: {row:?}"
        );
        assert_eq!(
            row.get("refusal").and_then(JsonValue::as_str),
            Some("FROB-REF-829"),
            "{name}: {row:?}"
        );
    }

    // 4. Offering a point-only fixed query against an interval bundle (and vice versa) MUST reject.
    let fixed_q = serialize_canonical(&query_of(&fixed_doc)).into_bytes();
    let (code_q, row_q) = run_cli(
        "tamper-fixed-query-on-interval",
        &mut open_5_16,
        Some(&fixed_q),
        false,
    );
    assert_eq!(code_q, Some(3));
    assert_eq!(
        row_q.get("rule").and_then(JsonValue::as_str),
        Some("query.domain")
    );
    assert_eq!(
        row_q.get("refusal").and_then(JsonValue::as_str),
        Some("FROB-REF-826")
    );
}
