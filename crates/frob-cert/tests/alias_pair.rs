//! Independent std-only `frob-cert` tests for the `alias-pair` v1 docking exclusion checker.
//! Verifies all four valid exclusion reasons and rejects 20+ single-field mutations.

use std::fs;
use std::process::Command;
use std::time::{SystemTime, UNIX_EPOCH};

use frob_cert::Verdict;
use frob_cert::audit_bytes_with_query;
use frob_cert::blake3;
use frob_cert::json::{JsonValue, parse_canonical, serialize_canonical};
use frob_cert::kinds::alias_pair::{COMMAND_BOUND_INTERVAL_CHART, READING_ERROR_INTERVAL_CHART};
use frob_cert::kinds::rules::RuleId;
use frob_cert::limits::{COMPILED_LIMITS, Limits, RULE_LIMITS_EXCEEDED};

#[derive(Clone, Copy)]
struct AliasBundleSpec<'a> {
    gains: &'a [&'a str],
    bound: &'a str,
    error: &'a str,
    arrival: &'a str,
    merged: bool,
    gain_a: &'a str,
    gain_b: &'a str,
    reason: &'a str,
    probe: &'a str,
    shared_reading: &'a str,
}

fn build_alias_bundle_with_domain(
    spec: &AliasBundleSpec<'_>,
    domain: JsonValue,
) -> (Vec<u8>, Vec<u8>) {
    let AliasBundleSpec {
        gains,
        bound,
        error,
        arrival,
        merged,
        gain_a,
        gain_b,
        reason,
        probe,
        shared_reading,
    } = *spec;
    let mut game_fields: Vec<(String, JsonValue)> = vec![
        ("command_bound".into(), JsonValue::Str(bound.into())),
        (
            "gain_persistence".into(),
            JsonValue::Str("fixed-per-execution".into()),
        ),
        (
            "gain_support".into(),
            JsonValue::Arr(gains.iter().map(|s| JsonValue::Str((*s).into())).collect()),
        ),
        ("initial_position".into(), JsonValue::Str("0".into())),
        ("initial_velocity".into(), JsonValue::Str("0".into())),
        ("packet_arrival_time".into(), JsonValue::Str(arrival.into())),
        ("packet_sample_time".into(), JsonValue::Str("1".into())),
        ("reading_error".into(), JsonValue::Str(error.into())),
        ("terminal_comparator".into(), JsonValue::Str("==".into())),
        ("terminal_position".into(), JsonValue::Str("1".into())),
        ("terminal_velocity".into(), JsonValue::Str("0".into())),
    ];
    if merged {
        game_fields.push((
            "observation_channel".into(),
            JsonValue::Str("merged".into()),
        ));
    }
    game_fields.sort_by(|a, b| a.0.cmp(&b.0));
    let game = JsonValue::Obj(game_fields);
    let policy_class = JsonValue::Obj(vec![
        ("decision_makers".into(), JsonValue::Int(1)),
        ("indexing".into(), JsonValue::Str("nominal-design".into())),
        ("kind".into(), JsonValue::Str("causal".into())),
        ("randomization".into(), JsonValue::Str("none".into())),
    ]);
    let pc_hex = blake3::hash_hex(serialize_canonical(&policy_class).as_bytes());
    let quantifiers = JsonValue::Arr(vec![
        JsonValue::Str("exists_causal_policy_per_design".into()),
        JsonValue::Str("forall_admitted_worlds".into()),
        JsonValue::Str("forall_admitted_executions".into()),
    ]);
    let query_val = JsonValue::Obj(vec![
        ("assumptions".into(), JsonValue::Arr(vec![])),
        ("domain".into(), domain.clone()),
        (
            "model".into(),
            JsonValue::Str("docking:three-tick-rail-1d".into()),
        ),
        ("policy_class".into(), policy_class),
        ("quantifiers".into(), quantifiers.clone()),
        (
            "schema".into(),
            JsonValue::Str("frob.mission.query/1".into()),
        ),
        (
            "statement".into(),
            JsonValue::Obj(vec![
                ("game".into(), game.clone()),
                (
                    "profile".into(),
                    JsonValue::Str("three-tick-docking".into()),
                ),
                (
                    "schema".into(),
                    JsonValue::Str("frob.cert.payload.alias-pair/1".into()),
                ),
            ]),
        ),
    ]);
    let query_str = serialize_canonical(&query_val);
    let query_hex = blake3::hash_hex(query_str.as_bytes());

    let make_bundle = |merkle_root: &str| {
        JsonValue::Obj(vec![
            ("assumptions".into(), JsonValue::Arr(vec![])),
            (
                "authorization".into(),
                JsonValue::Obj(vec![
                    ("execution_authorized".into(), JsonValue::Bool(false)),
                    ("hardware_safety_signoff".into(), JsonValue::Bool(false)),
                    ("sim_to_real_certified".into(), JsonValue::Bool(false)),
                ]),
            ),
            (
                "checker".into(),
                JsonValue::Obj(vec![
                    ("build".into(), JsonValue::Str("0.0.1".into())),
                    ("name".into(), JsonValue::Str("frob-verify".into())),
                ]),
            ),
            (
                "claim".into(),
                JsonValue::Obj(vec![
                    ("class".into(), JsonValue::Str("Certified".into())),
                    ("horizon".into(), JsonValue::Str("three-unit-ticks".into())),
                    ("kind".into(), JsonValue::Str("family-exclusion".into())),
                    ("quantifiers".into(), quantifiers.clone()),
                ]),
            ),
            (
                "definitions".into(),
                JsonValue::Obj(vec![
                    (
                        "clocks".into(),
                        JsonValue::Arr(vec![JsonValue::Str("docking-clock".into())]),
                    ),
                    (
                        "frame".into(),
                        JsonValue::Str("docking rail 1D, +x toward dock".into()),
                    ),
                    (
                        "ports_ordered".into(),
                        JsonValue::Arr(vec![JsonValue::Str("actuator".into())]),
                    ),
                    ("units".into(), JsonValue::Str("SI".into())),
                ]),
            ),
            ("domain".into(), domain.clone()),
            ("expected_verdict".into(), JsonValue::Str("accept".into())),
            (
                "lineage".into(),
                JsonValue::Obj(vec![
                    ("alpha_spend".into(), JsonValue::Arr(vec![])),
                    ("merkle_root".into(), JsonValue::Str(merkle_root.into())),
                ]),
            ),
            (
                "plant".into(),
                JsonValue::Obj(vec![
                    (
                        "model".into(),
                        JsonValue::Str("docking:three-tick-rail-1d".into()),
                    ),
                    ("policy_class".into(), JsonValue::Str(pc_hex.clone())),
                ]),
            ),
            (
                "proof".into(),
                JsonValue::Obj(vec![
                    ("kind".into(), JsonValue::Str("alias-pair".into())),
                    (
                        "payload".into(),
                        JsonValue::Obj(vec![
                            ("game".into(), game.clone()),
                            (
                                "profile".into(),
                                JsonValue::Str("three-tick-docking".into()),
                            ),
                            (
                                "schema".into(),
                                JsonValue::Str("frob.cert.payload.alias-pair/1".into()),
                            ),
                            (
                                "witness".into(),
                                JsonValue::Obj(vec![
                                    ("gain_a".into(), JsonValue::Str(gain_a.into())),
                                    ("gain_b".into(), JsonValue::Str(gain_b.into())),
                                    ("probe".into(), JsonValue::Str(probe.into())),
                                    ("reason".into(), JsonValue::Str(reason.into())),
                                    (
                                        "shared_reading".into(),
                                        JsonValue::Str(shared_reading.into()),
                                    ),
                                ]),
                            ),
                        ]),
                    ),
                    (
                        "primitive_equations".into(),
                        JsonValue::Arr(vec![
                            JsonValue::Str("v[k+1] = v[k] + gain*u[k]".into()),
                            JsonValue::Str("x[k+1] = x[k] + v[k] + gain*u[k]/2".into()),
                            JsonValue::Str("reading = v[1] + error".into()),
                            JsonValue::Str("abs(u[k]) <= command_bound".into()),
                            JsonValue::Str("x[3] == 1".into()),
                            JsonValue::Str("v[3] == 0".into()),
                        ]),
                    ),
                    ("version".into(), JsonValue::Int(1)),
                ]),
            ),
            (
                "query".into(),
                JsonValue::Obj(vec![
                    ("blake3".into(), JsonValue::Str(query_hex.clone())),
                    ("bytes".into(), JsonValue::Str(query_str.clone())),
                ]),
            ),
            (
                "review".into(),
                JsonValue::Obj(vec![("equations_reviewed".into(), JsonValue::Bool(false))]),
            ),
            ("schema".into(), JsonValue::Str("frob.cert/1".into())),
        ])
    };
    let pre = serialize_canonical(&make_bundle(""));
    let root = blake3::hash_hex(pre.as_bytes());
    let final_str = serialize_canonical(&make_bundle(&root));
    (final_str.into_bytes(), query_str.into_bytes())
}

fn domain_json(chart: &str, lo: [&str; 2], hi: [&str; 2], closed: [bool; 2]) -> JsonValue {
    JsonValue::Obj(vec![
        (
            "cell".into(),
            JsonValue::Obj(vec![
                (
                    "closed".into(),
                    JsonValue::Arr(vec![JsonValue::Bool(closed[0]), JsonValue::Bool(closed[1])]),
                ),
                (
                    "hi".into(),
                    JsonValue::Arr(vec![
                        JsonValue::Str(hi[0].into()),
                        JsonValue::Str(hi[1].into()),
                    ]),
                ),
                (
                    "lo".into(),
                    JsonValue::Arr(vec![
                        JsonValue::Str(lo[0].into()),
                        JsonValue::Str(lo[1].into()),
                    ]),
                ),
            ]),
        ),
        ("chart".into(), JsonValue::Str(chart.into())),
    ])
}

fn build_alias_bundle(spec: &AliasBundleSpec<'_>) -> (Vec<u8>, Vec<u8>) {
    build_alias_bundle_with_domain(
        spec,
        domain_json(
            "fixed three-tick docking design",
            ["0", "1"],
            ["0", "1"],
            [true, true],
        ),
    )
}

fn replace_once(haystack: &[u8], needle: &str, replacement: &str) -> Vec<u8> {
    let s = std::str::from_utf8(haystack).unwrap();
    assert!(s.contains(needle), "needle `{needle}` not found in bundle");
    s.replacen(needle, replacement, 1).into_bytes()
}

fn reseal(bytes: &[u8]) -> Vec<u8> {
    let Ok(mut val) = parse_canonical(bytes, &COMPILED_LIMITS) else {
        return bytes.to_vec();
    };
    if let JsonValue::Obj(entries) = &mut val
        && let Some((_, JsonValue::Obj(lin))) = entries.iter_mut().find(|(k, _)| k == "lineage")
        && let Some((_, mr)) = lin.iter_mut().find(|(k, _)| k == "merkle_root")
    {
        *mr = JsonValue::Str(String::new());
        let root = blake3::hash_hex(serialize_canonical(&val).as_bytes());
        if let JsonValue::Obj(e2) = &mut val
            && let Some((_, JsonValue::Obj(l2))) = e2.iter_mut().find(|(k, _)| k == "lineage")
            && let Some((_, mr2)) = l2.iter_mut().find(|(k, _)| k == "merkle_root")
        {
            *mr2 = JsonValue::Str(root);
        }
    }
    serialize_canonical(&val).into_bytes()
}

#[test]
fn alias_pair_accepts_all_valid_docking_exclusions() {
    // 1. KA-099 strict boundary (U=3/4, eps=5/16 -> residual 0, witness reading 15/16).
    // Exact docking is strictly excluded, while approximate separating probes p -> (5/8)+
    // drive rest-terminal position error infimum to 0 (not 1/3).
    let (b99, q99) = build_alias_bundle(&AliasBundleSpec {
        gains: &["1", "2"],
        bound: "3/4",
        error: "5/16",
        arrival: "1",
        merged: false,
        gain_a: "1",
        gain_b: "2",
        reason: "observation-overlap",
        probe: "5/8",
        shared_reading: "15/16",
    });
    let rep99 = audit_bytes_with_query(&b99, Some(&q99), COMPILED_LIMITS, false);
    assert!(
        rep99.verdict.is_accept(),
        "KA-099 rejected: {:?}",
        rep99.verdict
    );
    let rec99 = rep99.recomputed_values.unwrap();
    assert_eq!(
        rec99.get("separation_residual").and_then(JsonValue::as_str),
        Some("0")
    );
    assert_eq!(
        rec99
            .get("worst_case_position_error_lb")
            .and_then(JsonValue::as_str),
        Some("0")
    );

    // 2. KA-026 third gain 33/32 at eps=1/64 -> worst-case error lb == 1/65.
    let (b26, q26) = build_alias_bundle(&AliasBundleSpec {
        gains: &["1", "33/32", "2"],
        bound: "3/4",
        error: "1/64",
        arrival: "1",
        merged: false,
        gain_a: "1",
        gain_b: "33/32",
        reason: "observation-overlap",
        probe: "5/8",
        shared_reading: "65/102",
    });
    // Exact midpoint of [5/8 - 1/64, 5/8 + 1/64] ∩ [165/256 - 1/64, 165/256 + 1/64]:
    // 5/8 = 160/256, 165/256; overlap is [161/256, 164/256], midpoint = 325/512!
    let _ = (b26, q26);
    let (b26, q26) = build_alias_bundle(&AliasBundleSpec {
        gains: &["1", "33/32", "2"],
        bound: "3/4",
        error: "1/64",
        arrival: "1",
        merged: false,
        gain_a: "1",
        gain_b: "33/32",
        reason: "observation-overlap",
        probe: "5/8",
        shared_reading: "325/512",
    });
    let rep26 = audit_bytes_with_query(&b26, Some(&q26), COMPILED_LIMITS, false);
    assert!(
        rep26.verdict.is_accept(),
        "KA-026 rejected: {:?}",
        rep26.verdict
    );
    let rec26 = rep26.recomputed_values.unwrap();
    assert_eq!(
        rec26
            .get("worst_case_position_error_lb")
            .and_then(JsonValue::as_str),
        Some("1/65")
    );

    // 3. KA-025 late packet (arrival=3 > 1) -> all-alias rest-terminal lb == 1/3.
    let (b25, q25) = build_alias_bundle(&AliasBundleSpec {
        gains: &["1", "2"],
        bound: "3/4",
        error: "0",
        arrival: "3",
        merged: false,
        gain_a: "1",
        gain_b: "2",
        reason: "late-packet",
        probe: "5/8",
        shared_reading: "15/16",
    });
    let rep25 = audit_bytes_with_query(&b25, Some(&q25), COMPILED_LIMITS, false);
    assert!(
        rep25.verdict.is_accept(),
        "KA-025 rejected: {:?}",
        rep25.verdict
    );
    assert_eq!(
        rep25
            .recomputed_values
            .unwrap()
            .get("worst_case_position_error_lb")
            .and_then(JsonValue::as_str),
        Some("1/3")
    );

    // 4. Merged observations channel -> all-alias rest-terminal lb == 1/3.
    let (bm, qm) = build_alias_bundle(&AliasBundleSpec {
        gains: &["1", "2"],
        bound: "3/4",
        error: "0",
        arrival: "1",
        merged: true,
        gain_a: "1",
        gain_b: "2",
        reason: "merged-observations",
        probe: "5/8",
        shared_reading: "15/16",
    });
    let repm = audit_bytes_with_query(&bm, Some(&qm), COMPILED_LIMITS, false);
    assert!(
        repm.verdict.is_accept(),
        "merged rejected: {:?}",
        repm.verdict
    );
    assert_eq!(
        repm.recomputed_values
            .unwrap()
            .get("worst_case_position_error_lb")
            .and_then(JsonValue::as_str),
        Some("1/3")
    );

    // 5. Empty probe intersection (gains 1/2 and 4 at U=1/2, eps=0, on-time):
    // separating probe p=15/34 achieves rest-terminal error 9/17 < 7/9.
    let (be, qe) = build_alias_bundle(&AliasBundleSpec {
        gains: &["1/2", "4"],
        bound: "1/2",
        error: "0",
        arrival: "1",
        merged: false,
        gain_a: "1/2",
        gain_b: "4",
        reason: "empty-probe-intersection",
        probe: "0",
        shared_reading: "0",
    });
    let repe = audit_bytes_with_query(&be, Some(&qe), COMPILED_LIMITS, false);
    assert!(
        repe.verdict.is_accept(),
        "empty-probe rejected: {:?}",
        repe.verdict
    );
    assert_eq!(
        repe.recomputed_values
            .unwrap()
            .get("worst_case_position_error_lb")
            .and_then(JsonValue::as_str),
        Some("9/17")
    );
}

#[test]
fn alias_pair_recomputes_sound_rest_terminal_bounds_across_regimes() {
    let cases: [(&str, AliasBundleSpec<'_>, &str); 10] = [
        (
            "disjoint_nonempty_empty_probe_separating",
            AliasBundleSpec {
                gains: &["1", "4"],
                bound: "1/2",
                error: "0",
                arrival: "1",
                merged: false,
                gain_a: "1",
                gain_b: "4",
                reason: "empty-probe-intersection",
                probe: "0",
                shared_reading: "0",
            },
            "1/9",
        ),
        (
            "empty_probe_late_packet_forces_all_alias",
            AliasBundleSpec {
                gains: &["1/2", "4"],
                bound: "1/2",
                error: "0",
                arrival: "2",
                merged: false,
                gain_a: "1/2",
                gain_b: "4",
                reason: "empty-probe-intersection",
                probe: "0",
                shared_reading: "0",
            },
            "7/9",
        ),
        (
            "empty_probe_merged_forces_all_alias",
            AliasBundleSpec {
                gains: &["1/2", "4"],
                bound: "1/2",
                error: "0",
                arrival: "1",
                merged: true,
                gain_a: "1/2",
                gain_b: "4",
                reason: "empty-probe-intersection",
                probe: "0",
                shared_reading: "0",
            },
            "7/9",
        ),
        (
            "empty_probe_large_eps_all_alias",
            AliasBundleSpec {
                gains: &["1/2", "4"],
                bound: "1/2",
                error: "1",
                arrival: "1",
                merged: false,
                gain_a: "1/2",
                gain_b: "4",
                reason: "empty-probe-intersection",
                probe: "0",
                shared_reading: "0",
            },
            "7/9",
        ),
        (
            "overlap_separating_beats_alias",
            AliasBundleSpec {
                gains: &["1", "2"],
                bound: "3/4",
                error: "11/32",
                arrival: "1",
                merged: false,
                gain_a: "1",
                gain_b: "2",
                reason: "observation-overlap",
                probe: "5/8",
                shared_reading: "15/16",
            },
            "1/4",
        ),
        (
            "overlap_exact_crossover_tie",
            AliasBundleSpec {
                gains: &["1", "2"],
                bound: "3/4",
                error: "17/48",
                arrival: "1",
                merged: false,
                gain_a: "1",
                gain_b: "2",
                reason: "observation-overlap",
                probe: "5/8",
                shared_reading: "15/16",
            },
            "1/3",
        ),
        (
            "overlap_alias_beats_separating",
            AliasBundleSpec {
                gains: &["1", "2"],
                bound: "3/4",
                error: "23/64",
                arrival: "1",
                merged: false,
                gain_a: "1",
                gain_b: "2",
                reason: "observation-overlap",
                probe: "5/8",
                shared_reading: "15/16",
            },
            "1/3",
        ),
        (
            "overlap_all_alias_threshold",
            AliasBundleSpec {
                gains: &["1", "2"],
                bound: "3/4",
                error: "3/8",
                arrival: "1",
                merged: false,
                gain_a: "1",
                gain_b: "2",
                reason: "observation-overlap",
                probe: "5/8",
                shared_reading: "15/16",
            },
            "1/3",
        ),
        (
            "cap_binding_late_packet",
            AliasBundleSpec {
                gains: &["1/4", "1/2"],
                bound: "1/2",
                error: "0",
                arrival: "3",
                merged: false,
                gain_a: "1/4",
                gain_b: "1/2",
                reason: "late-packet",
                probe: "1/2",
                shared_reading: "3/16",
            },
            "3/4",
        ),
        (
            "cap_binding_merged_channel",
            AliasBundleSpec {
                gains: &["1/4", "1/2"],
                bound: "1/2",
                error: "0",
                arrival: "1",
                merged: true,
                gain_a: "1/4",
                gain_b: "1/2",
                reason: "merged-observations",
                probe: "1/2",
                shared_reading: "3/16",
            },
            "3/4",
        ),
    ];

    for (name, spec, expected_lb) in &cases {
        let (bundle, query) = build_alias_bundle(spec);
        let rep = audit_bytes_with_query(&bundle, Some(&query), COMPILED_LIMITS, false);
        assert!(
            rep.verdict.is_accept(),
            "case `{name}` rejected: {:?}",
            rep.verdict
        );
        let rec = rep.recomputed_values.unwrap();
        assert_eq!(
            rec.get("worst_case_position_error_lb")
                .and_then(JsonValue::as_str),
            Some(*expected_lb),
            "case `{name}` recomputed unexpected bound: {rec:?}"
        );
    }

    // Tight ExactWork / bit limits still govern the new bound recomputation:
    // on `cases[5]` (eps=17/48), every input and overlap check stays <= 6 bits, while
    // `rest_terminal_error_lb` forms intermediates > 63 (e.g. 11/20 - 17/24 -> den 120, 7 bits).
    let (bundle, query) = build_alias_bundle(&cases[5].1);
    let tight = Limits {
        max_bigint_bits: 16,
        ..COMPILED_LIMITS
    };
    let rep_ok = audit_bytes_with_query(&bundle, Some(&query), tight, false);
    assert!(
        rep_ok.verdict.is_accept(),
        "reasonable 16-bit limit should pass"
    );
    let too_tight = Limits {
        max_bigint_bits: 6,
        ..COMPILED_LIMITS
    };
    let rep_rej = audit_bytes_with_query(&bundle, Some(&query), too_tight, false);
    assert!(
        matches!(
            rep_rej.verdict,
            Verdict::Reject {
                rule: RULE_LIMITS_EXCEEDED,
                ..
            }
        ),
        "6-bit limit must reject with limits.exceeded inside rest_terminal_error_lb: {:?}",
        rep_rej.verdict
    );
}

#[test]
fn alias_pair_open_upper_boundary_shift_and_multi_gain_pair_selection() {
    // 1. Open-upper boundary shift (#57045): at {1, 2}, eps=3/10, closed U*=7/10 has exact
    // rest-terminal infimum 0 (strictly separating probes exist in (3/5, 7/10]), whereas the
    // open-upper midpoint U=3/5 of [1/2, 7/10) is all-alias and recomputes 1/3.
    let (b_hi, q_hi) = build_alias_bundle(&AliasBundleSpec {
        gains: &["1", "2"],
        bound: "7/10",
        error: "3/10",
        arrival: "1",
        merged: false,
        gain_a: "1",
        gain_b: "2",
        reason: "observation-overlap",
        probe: "3/5",
        shared_reading: "9/10",
    });
    let rep_hi = audit_bytes_with_query(&b_hi, Some(&q_hi), COMPILED_LIMITS, false);
    assert!(
        rep_hi.verdict.is_accept(),
        "U=7/10 rejected: {:?}",
        rep_hi.verdict
    );
    let rec_hi = rep_hi.recomputed_values.unwrap();
    assert_eq!(
        rec_hi
            .get("separation_residual")
            .and_then(JsonValue::as_str),
        Some("0")
    );
    assert_eq!(
        rec_hi
            .get("worst_case_position_error_lb")
            .and_then(JsonValue::as_str),
        Some("0")
    );

    let (b_mid, q_mid) = build_alias_bundle(&AliasBundleSpec {
        gains: &["1", "2"],
        bound: "3/5",
        error: "3/10",
        arrival: "1",
        merged: false,
        gain_a: "1",
        gain_b: "2",
        reason: "observation-overlap",
        probe: "11/20",
        shared_reading: "33/40",
    });
    let rep_mid = audit_bytes_with_query(&b_mid, Some(&q_mid), COMPILED_LIMITS, false);
    assert!(
        rep_mid.verdict.is_accept(),
        "U=3/5 rejected: {:?}",
        rep_mid.verdict
    );
    let rec_mid = rep_mid.recomputed_values.unwrap();
    assert_eq!(
        rec_mid
            .get("separation_residual")
            .and_then(JsonValue::as_str),
        Some("-1/20")
    );
    assert_eq!(
        rec_mid
            .get("worst_case_position_error_lb")
            .and_then(JsonValue::as_str),
        Some("1/3")
    );

    // 2. Multi-gain (|G| = 3) same-game pair selection:
    // At {1, 33/32, 2}, U=3/4, eps=3/8, BOTH (1, 33/32) -> 1/65 and (1, 2) -> 1/3 are valid
    // aliasing pairs and exact for their selected pair; at eps=1/64 (KA-026), (1, 2) MUST reject.
    for (ga, gb, reading, expected_lb) in [
        ("1", "33/32", "325/512", "1/65"),
        ("1", "2", "15/16", "1/3"),
    ] {
        let (b, q) = build_alias_bundle(&AliasBundleSpec {
            gains: &["1", "33/32", "2"],
            bound: "3/4",
            error: "3/8",
            arrival: "1",
            merged: false,
            gain_a: ga,
            gain_b: gb,
            reason: "observation-overlap",
            probe: "5/8",
            shared_reading: reading,
        });
        let rep = audit_bytes_with_query(&b, Some(&q), COMPILED_LIMITS, false);
        assert!(
            rep.verdict.is_accept(),
            "pair ({ga},{gb}) rejected: {:?}",
            rep.verdict
        );
        assert_eq!(
            rep.recomputed_values
                .unwrap()
                .get("worst_case_position_error_lb")
                .and_then(JsonValue::as_str),
            Some(expected_lb)
        );
    }

    let (b_bad, q_bad) = build_alias_bundle(&AliasBundleSpec {
        gains: &["1", "33/32", "2"],
        bound: "3/4",
        error: "1/64",
        arrival: "1",
        merged: false,
        gain_a: "1",
        gain_b: "2",
        reason: "observation-overlap",
        probe: "5/8",
        shared_reading: "15/16",
    });
    let rep_bad = audit_bytes_with_query(&b_bad, Some(&q_bad), COMPILED_LIMITS, false);
    assert!(
        rep_bad.verdict.is_reject(),
        "separable pair (1, 2) at eps=1/64 must reject: {:?}",
        rep_bad.verdict
    );
}

#[test]
fn alias_pair_rejects_feasible_games_and_twenty_single_field_mutations() {
    // False exclusion attempts on feasible KA-023 / KA-103 games MUST ALL BE REJECTED!
    for (reason, probe, reading) in [
        ("observation-overlap", "5/8", "15/16"),
        ("late-packet", "5/8", "15/16"),
        ("merged-observations", "5/8", "15/16"),
        ("empty-probe-intersection", "0", "0"),
    ] {
        let (b, q) = build_alias_bundle(&AliasBundleSpec {
            gains: &["1", "2"],
            bound: "3/4",
            error: "1/4",
            arrival: "1",
            merged: false,
            gain_a: "1",
            gain_b: "2",
            reason,
            probe,
            shared_reading: reading,
        });
        let rep = audit_bytes_with_query(&b, Some(&q), COMPILED_LIMITS, false);
        assert!(
            rep.verdict.is_reject(),
            "feasible game must reject false {reason} exclusion"
        );
    }

    // 20 single-field mutations on a valid KA-099 bundle MUST ALL BE REJECTED!
    let (valid_b, valid_q) = build_alias_bundle(&AliasBundleSpec {
        gains: &["1", "2"],
        bound: "3/4",
        error: "5/16",
        arrival: "1",
        merged: false,
        gain_a: "1",
        gain_b: "2",
        reason: "observation-overlap",
        probe: "5/8",
        shared_reading: "15/16",
    });
    assert!(
        audit_bytes_with_query(&valid_b, Some(&valid_q), COMPILED_LIMITS, false)
            .verdict
            .is_accept()
    );

    let mutations: [(&str, &str, &str); 20] = [
        (
            "gain_a_not_in_support",
            "\"gain_a\":\"1\"",
            "\"gain_a\":\"3/2\"",
        ),
        (
            "gain_b_not_in_support",
            "\"gain_b\":\"2\"",
            "\"gain_b\":\"3\"",
        ),
        (
            "gain_order_swapped",
            "\"gain_a\":\"1\",\"gain_b\":\"2\"",
            "\"gain_a\":\"2\",\"gain_b\":\"1\"",
        ),
        (
            "equal_gains",
            "\"gain_a\":\"1\",\"gain_b\":\"2\"",
            "\"gain_a\":\"1\",\"gain_b\":\"1\"",
        ),
        ("probe_not_max", "\"probe\":\"5/8\"", "\"probe\":\"1/2\""),
        ("probe_out_of_bound", "\"probe\":\"5/8\"", "\"probe\":\"1\""),
        (
            "shared_reading_high",
            "\"shared_reading\":\"15/16\"",
            "\"shared_reading\":\"1\"",
        ),
        (
            "shared_reading_low",
            "\"shared_reading\":\"15/16\"",
            "\"shared_reading\":\"7/8\"",
        ),
        (
            "wrong_reason_late",
            "\"reason\":\"observation-overlap\"",
            "\"reason\":\"late-packet\"",
        ),
        (
            "wrong_reason_merged",
            "\"reason\":\"observation-overlap\"",
            "\"reason\":\"merged-observations\"",
        ),
        (
            "wrong_reason_empty",
            "\"reason\":\"observation-overlap\"",
            "\"reason\":\"empty-probe-intersection\"",
        ),
        (
            "unknown_reason",
            "\"reason\":\"observation-overlap\"",
            "\"reason\":\"bogus\"",
        ),
        (
            "claim_kind_inclusion",
            "\"kind\":\"family-exclusion\"",
            "\"kind\":\"family-inclusion\"",
        ),
        (
            "claim_class_proved",
            "\"class\":\"Certified\"",
            "\"class\":\"Proved\"",
        ),
        (
            "auth_exec_true",
            "\"execution_authorized\":false",
            "\"execution_authorized\":true",
        ),
        (
            "auth_hw_true",
            "\"hardware_safety_signoff\":false",
            "\"hardware_safety_signoff\":true",
        ),
        (
            "auth_sim2real_true",
            "\"sim_to_real_certified\":false",
            "\"sim_to_real_certified\":true",
        ),
        (
            "payload_error_lowered",
            "\"reading_error\":\"5/16\"",
            "\"reading_error\":\"1/4\"",
        ),
        (
            "payload_bound_raised",
            "\"command_bound\":\"3/4\"",
            "\"command_bound\":\"1\"",
        ),
        ("float_in_witness", "\"probe\":\"5/8\"", "\"probe\":0.625"),
    ];
    for (name, before, after) in mutations {
        let mutated = reseal(&replace_once(&valid_b, before, after));
        let rep = audit_bytes_with_query(&mutated, Some(&valid_q), COMPILED_LIMITS, false);
        assert!(
            rep.verdict.is_reject(),
            "single-field mutation `{name}` was NOT rejected: {:?}",
            rep.verdict
        );
    }
}

#[test]
fn alias_pair_interval_domains_verify_open_endpoints_and_reject_splicing() {
    // 1. Open-upper exclusion [1/2, 2/3) for {3/4, 1}, eps = 0:
    // accepted with representative U = 7/12 (lb = 1/8) and exact cell infimum 0 at U_hi = 2/3.
    let spec_3_4 = AliasBundleSpec {
        gains: &["3/4", "1"],
        bound: "7/12",
        error: "0",
        arrival: "1",
        merged: false,
        gain_a: "3/4",
        gain_b: "1",
        reason: "empty-probe-intersection",
        probe: "0",
        shared_reading: "0",
    };
    let (b_open, q_open) = build_alias_bundle_with_domain(
        &spec_3_4,
        domain_json(
            COMMAND_BOUND_INTERVAL_CHART,
            ["1", "2"],
            ["2", "3"],
            [true, false],
        ),
    );
    let rep_open = audit_bytes_with_query(&b_open, Some(&q_open), COMPILED_LIMITS, false);
    assert!(
        rep_open.verdict.is_accept(),
        "open [1/2, 2/3) rejected: {:?}",
        rep_open.verdict
    );
    let rec_open = rep_open.recomputed_values.unwrap();
    assert_eq!(
        rec_open.get("domain_parameter").and_then(JsonValue::as_str),
        Some("command_bound")
    );
    assert_eq!(
        rec_open.get("domain_hi").and_then(JsonValue::as_str),
        Some("2/3")
    );
    assert_eq!(
        rec_open
            .get("worst_case_position_error_lb")
            .and_then(JsonValue::as_str),
        Some("1/8")
    );
    assert_eq!(
        rec_open
            .get("cell_worst_case_position_error_lb")
            .and_then(JsonValue::as_str),
        Some("0")
    );

    // Closed [1/2, 2/3] MUST reject (at U = 2/3 probe 2/3 is feasible) and forged [1/2, 7/10) MUST reject!
    for (hi, closed, label) in [
        (["2", "3"], [true, true], "closed [1/2, 2/3]"),
        (["7", "10"], [true, false], "forged open [1/2, 7/10)"),
    ] {
        let (b_bad, q_bad) = build_alias_bundle_with_domain(
            &spec_3_4,
            domain_json(COMMAND_BOUND_INTERVAL_CHART, ["1", "2"], hi, closed),
        );
        let rep = audit_bytes_with_query(&b_bad, Some(&q_bad), COMPILED_LIMITS, false);
        assert!(
            matches!(
                rep.verdict,
                Verdict::Reject { rule, .. } if rule == RuleId::AliasPairCheckFailed.as_str()
            ),
            "{label} must reject with alias-pair.check-failed: {:?}",
            rep.verdict
        );
    }

    // Representative U = 2/3 outside open upper [1/2, 2/3) MUST reject.
    let mut spec_rep_out = spec_3_4;
    spec_rep_out.bound = "2/3";
    let (b_out, q_out) = build_alias_bundle_with_domain(
        &spec_rep_out,
        domain_json(
            COMMAND_BOUND_INTERVAL_CHART,
            ["1", "2"],
            ["2", "3"],
            [true, false],
        ),
    );
    let rep_out = audit_bytes_with_query(&b_out, Some(&q_out), COMPILED_LIMITS, false);
    assert!(matches!(
        rep_out.verdict,
        Verdict::Reject { rule, .. } if rule == RuleId::AliasPairCheckFailed.as_str()
    ));

    // 2. Regression for {1, 2}, eps = 3/10: prevent splicing a genuine U = 3/5 bundle onto
    // an open interval exceeding 3/5 or 7/10!
    let spec_3_5 = AliasBundleSpec {
        gains: &["1", "2"],
        bound: "3/5",
        error: "3/10",
        arrival: "1",
        merged: false,
        gain_a: "1",
        gain_b: "2",
        reason: "observation-overlap",
        probe: "11/20",
        shared_reading: "33/40",
    };
    // Genuine closed [1/2, 3/5] accepts with both rep_lb and cell_lb == 1/3.
    let (b_35, q_35) = build_alias_bundle_with_domain(
        &spec_3_5,
        domain_json(
            COMMAND_BOUND_INTERVAL_CHART,
            ["1", "2"],
            ["3", "5"],
            [true, true],
        ),
    );
    let rep_35 = audit_bytes_with_query(&b_35, Some(&q_35), COMPILED_LIMITS, false);
    assert!(
        rep_35.verdict.is_accept(),
        "[1/2, 3/5] rejected: {:?}",
        rep_35.verdict
    );
    let rec_35 = rep_35.recomputed_values.unwrap();
    assert_eq!(
        rec_35
            .get("worst_case_position_error_lb")
            .and_then(JsonValue::as_str),
        Some("1/3")
    );
    assert_eq!(
        rec_35
            .get("cell_worst_case_position_error_lb")
            .and_then(JsonValue::as_str),
        Some("1/3")
    );

    // Splicing U = 3/5 witness (probe = 11/20) onto [1/2, 7/10) OR [1/2, 3/4) MUST reject!
    for (hi, label) in [
        (["7", "10"], "splice U=3/5 onto [1/2, 7/10)"),
        (["3", "4"], "splice U=3/5 onto [1/2, 3/4)"),
    ] {
        let (b_sp, q_sp) = build_alias_bundle_with_domain(
            &spec_3_5,
            domain_json(COMMAND_BOUND_INTERVAL_CHART, ["1", "2"], hi, [true, false]),
        );
        let rep_sp = audit_bytes_with_query(&b_sp, Some(&q_sp), COMPILED_LIMITS, false);
        assert!(
            matches!(
                rep_sp.verdict,
                Verdict::Reject { rule, .. } if rule == RuleId::AliasPairCheckFailed.as_str()
            ),
            "{label} must reject: {:?}",
            rep_sp.verdict
        );
    }

    // True upper-endpoint witness (probe = 3/5, shared = 9/10) on [1/2, 7/10) with u_rep = 3/5:
    // accepts with residual 0, rep_lb = 1/3, and exact cell_lb = 0; forged [1/2, 3/4) rejects!
    let spec_7_10_rep = AliasBundleSpec {
        gains: &["1", "2"],
        bound: "3/5",
        error: "3/10",
        arrival: "1",
        merged: false,
        gain_a: "1",
        gain_b: "2",
        reason: "observation-overlap",
        probe: "3/5",
        shared_reading: "9/10",
    };
    let (b_710_open, q_710_open) = build_alias_bundle_with_domain(
        &spec_7_10_rep,
        domain_json(
            COMMAND_BOUND_INTERVAL_CHART,
            ["1", "2"],
            ["7", "10"],
            [true, false],
        ),
    );
    let rep_710 = audit_bytes_with_query(&b_710_open, Some(&q_710_open), COMPILED_LIMITS, false);
    assert!(
        rep_710.verdict.is_accept(),
        "valid [1/2, 7/10) rejected: {:?}",
        rep_710.verdict
    );
    let rec_710 = rep_710.recomputed_values.unwrap();
    assert_eq!(
        rec_710
            .get("separation_residual")
            .and_then(JsonValue::as_str),
        Some("0")
    );
    assert_eq!(
        rec_710
            .get("worst_case_position_error_lb")
            .and_then(JsonValue::as_str),
        Some("1/3")
    );
    assert_eq!(
        rec_710
            .get("cell_worst_case_position_error_lb")
            .and_then(JsonValue::as_str),
        Some("0")
    );

    let (b_710_forged, q_710_forged) = build_alias_bundle_with_domain(
        &spec_7_10_rep,
        domain_json(
            COMMAND_BOUND_INTERVAL_CHART,
            ["1", "2"],
            ["3", "4"],
            [true, false],
        ),
    );
    let rep_forged =
        audit_bytes_with_query(&b_710_forged, Some(&q_710_forged), COMPILED_LIMITS, false);
    assert!(matches!(
        rep_forged.verdict,
        Verdict::Reject { rule, .. } if rule == RuleId::AliasPairCheckFailed.as_str()
    ));

    // 3. reading_error interval exclusions: [5/16, 1/2] accepted (cell_lb = 0 even at rep 3/8),
    // while [1/4, 1/2] and (1/4, 1/2] reject because lo = 1/4 is separable.
    let spec_eps_hi = AliasBundleSpec {
        gains: &["1", "2"],
        bound: "3/4",
        error: "3/8",
        arrival: "1",
        merged: false,
        gain_a: "1",
        gain_b: "2",
        reason: "observation-overlap",
        probe: "5/8",
        shared_reading: "15/16",
    };
    let (b_eps_ok, q_eps_ok) = build_alias_bundle_with_domain(
        &spec_eps_hi,
        domain_json(
            READING_ERROR_INTERVAL_CHART,
            ["5", "16"],
            ["1", "2"],
            [true, true],
        ),
    );
    let rep_eps_ok = audit_bytes_with_query(&b_eps_ok, Some(&q_eps_ok), COMPILED_LIMITS, false);
    assert!(
        rep_eps_ok.verdict.is_accept(),
        "[5/16, 1/2] rejected: {:?}",
        rep_eps_ok.verdict
    );
    let rec_eps = rep_eps_ok.recomputed_values.unwrap();
    assert_eq!(
        rec_eps
            .get("worst_case_position_error_lb")
            .and_then(JsonValue::as_str),
        Some("1/3")
    );
    assert_eq!(
        rec_eps
            .get("cell_worst_case_position_error_lb")
            .and_then(JsonValue::as_str),
        Some("0")
    );

    for (closed, label) in [([true, true], "[1/4, 1/2]"), ([false, true], "(1/4, 1/2]")] {
        let (b_eps_bad, q_eps_bad) = build_alias_bundle_with_domain(
            &spec_eps_hi,
            domain_json(READING_ERROR_INTERVAL_CHART, ["1", "4"], ["1", "2"], closed),
        );
        let rep_bad = audit_bytes_with_query(&b_eps_bad, Some(&q_eps_bad), COMPILED_LIMITS, false);
        assert!(
            matches!(
                rep_bad.verdict,
                Verdict::Reject { rule, .. } if rule == RuleId::AliasPairCheckFailed.as_str()
            ),
            "{label} must reject: {:?}",
            rep_bad.verdict
        );
    }

    // 4. Preserve KA-025 (late), merged, and KA-026 (3-gain) on interval domains + offered query mismatch.
    for (spec, expected_cell_lb, label) in [
        (
            AliasBundleSpec {
                gains: &["1", "2"],
                bound: "3/4",
                error: "0",
                arrival: "3",
                merged: false,
                gain_a: "1",
                gain_b: "2",
                reason: "late-packet",
                probe: "5/8",
                shared_reading: "15/16",
            },
            "1/3",
            "KA-025 late interval",
        ),
        (
            AliasBundleSpec {
                gains: &["1", "2"],
                bound: "3/4",
                error: "0",
                arrival: "1",
                merged: true,
                gain_a: "1",
                gain_b: "2",
                reason: "merged-observations",
                probe: "5/8",
                shared_reading: "15/16",
            },
            "1/3",
            "merged interval",
        ),
        (
            AliasBundleSpec {
                gains: &["1", "33/32", "2"],
                bound: "3/4",
                error: "1/64",
                arrival: "1",
                merged: false,
                gain_a: "1",
                gain_b: "33/32",
                reason: "observation-overlap",
                probe: "5/8",
                shared_reading: "325/512",
            },
            "1/65",
            "KA-026 3-gain interval",
        ),
    ] {
        let (b, q) = build_alias_bundle_with_domain(
            &spec,
            domain_json(
                COMMAND_BOUND_INTERVAL_CHART,
                ["1", "2"],
                ["3", "4"],
                [true, true],
            ),
        );
        let rep = audit_bytes_with_query(&b, Some(&q), COMPILED_LIMITS, false);
        assert!(
            rep.verdict.is_accept(),
            "{label} rejected: {:?}",
            rep.verdict
        );
        assert_eq!(
            rep.recomputed_values
                .unwrap()
                .get("cell_worst_case_position_error_lb")
                .and_then(JsonValue::as_str),
            Some(expected_cell_lb)
        );
    }

    // Offered query mutating interval closure [true, false] -> [true, true] MUST reject!
    let q_mut = replace_once(&q_open, "[true,false]", "[true,true]");
    let rep_qmut = audit_bytes_with_query(&b_open, Some(&q_mut), COMPILED_LIMITS, false);
    assert!(matches!(
        rep_qmut.verdict,
        Verdict::Reject { rule, .. } if rule == RuleId::QueryDomain.as_str()
    ));

    // Tight bigint limit rejects interval cell bound recomputation with limits.exceeded:
    // on [17/48, 1/2] with rep eps=3/8, every input fits in <= 6 bits, while computing
    // cell_err_lb at lo=17/48 forms denominator 120 (7 bits) inside rest_terminal_error_lb.
    let (b_eps_tight, q_eps_tight) = build_alias_bundle_with_domain(
        &spec_eps_hi,
        domain_json(
            READING_ERROR_INTERVAL_CHART,
            ["17", "48"],
            ["1", "2"],
            [true, true],
        ),
    );
    let ok_16 = Limits {
        max_bigint_bits: 16,
        ..COMPILED_LIMITS
    };
    assert!(
        audit_bytes_with_query(&b_eps_tight, Some(&q_eps_tight), ok_16, false)
            .verdict
            .is_accept()
    );
    let too_tight = Limits {
        max_bigint_bits: 6,
        ..COMPILED_LIMITS
    };
    let rep_lim = audit_bytes_with_query(&b_eps_tight, Some(&q_eps_tight), too_tight, false);
    assert!(matches!(
        rep_lim.verdict,
        Verdict::Reject {
            rule: RULE_LIMITS_EXCEEDED,
            ..
        }
    ));
}

#[test]
fn alias_pair_offline_interval_partition_small_margins_and_resealed_tamper() {
    type TamperCase = (&'static str, (Vec<u8>, Vec<u8>), RuleId);

    let suffix = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let directory = std::env::temp_dir().join(format!(
        "frob-alias-pair-interval-{}-{suffix}",
        std::process::id()
    ));
    fs::create_dir_all(&directory).unwrap();

    let run_cli = |name: &str,
                   bundle_bytes: &[u8],
                   query_bytes: &[u8],
                   check_roundtrip: bool|
     -> (Option<i32>, JsonValue) {
        let input = directory.join(format!("{name}.frobcert"));
        let query_path = directory.join(format!("{name}.query.json"));
        let roundtrip = directory.join(format!("{name}.roundtrip.frobcert"));
        fs::write(&input, bundle_bytes).unwrap();
        fs::write(&query_path, query_bytes).unwrap();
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
            assert_eq!(output.status.code(), Some(0), "{name}: {row:?}");
            assert_eq!(fs::read(&roundtrip).unwrap(), bundle_bytes);
        }
        (output.status.code(), row)
    };

    // 1. Point-only fixed proof omits interval metadata (`domain_parameter`,
    //    `cell_worst_case_position_error_lb`), cleanly distinguishing it from interval proofs.
    let (b_pt, q_pt) = build_alias_bundle(&AliasBundleSpec {
        gains: &["1", "2"],
        bound: "3/4",
        error: "5/16",
        arrival: "1",
        merged: false,
        gain_a: "1",
        gain_b: "2",
        reason: "observation-overlap",
        probe: "5/8",
        shared_reading: "15/16",
    });
    let (_, row_pt) = run_cli("fixed-ka099", &b_pt, &q_pt, true);
    let rec_pt = row_pt.get("recomputed_values").unwrap();
    assert!(rec_pt.get("domain_parameter").is_none());
    assert!(rec_pt.get("cell_worst_case_position_error_lb").is_none());

    // 2. Positive offline interval bundles across small-margin and open-endpoint regimes:
    // (a) {3/4, 1}, eps = 0, closed [1/2, 1997/3000] (2/3 - 1/1000) -> cell_lb = 3/2000.
    let (b_u_sm, q_u_sm) = build_alias_bundle_with_domain(
        &AliasBundleSpec {
            gains: &["3/4", "1"],
            bound: "7/12",
            error: "0",
            arrival: "1",
            merged: false,
            gain_a: "3/4",
            gain_b: "1",
            reason: "empty-probe-intersection",
            probe: "0",
            shared_reading: "0",
        },
        domain_json(
            COMMAND_BOUND_INTERVAL_CHART,
            ["1", "2"],
            ["1997", "3000"],
            [true, true],
        ),
    );
    let (_, row_u_sm) = run_cli("u-3-4-small-margin", &b_u_sm, &q_u_sm, true);
    let rec_u_sm = row_u_sm.get("recomputed_values").unwrap();
    assert_eq!(
        rec_u_sm
            .get("worst_case_position_error_lb")
            .and_then(JsonValue::as_str),
        Some("1/8")
    );
    assert_eq!(
        rec_u_sm
            .get("cell_worst_case_position_error_lb")
            .and_then(JsonValue::as_str),
        Some("3/2000")
    );

    // (b) {1, 2}, eps = 3/10, closed [1/2, 699/1000] (7/10 - 1/1000) -> residual -1/2000, cell_lb 1/500.
    let (b_710_sm, q_710_sm) = build_alias_bundle_with_domain(
        &AliasBundleSpec {
            gains: &["1", "2"],
            bound: "699/1000",
            error: "3/10",
            arrival: "1",
            merged: false,
            gain_a: "1",
            gain_b: "2",
            reason: "observation-overlap",
            probe: "1199/2000",
            shared_reading: "3597/4000",
        },
        domain_json(
            COMMAND_BOUND_INTERVAL_CHART,
            ["1", "2"],
            ["699", "1000"],
            [true, true],
        ),
    );
    let (_, row_710_sm) = run_cli("u-7-10-small-margin", &b_710_sm, &q_710_sm, true);
    let rec_710_sm = row_710_sm.get("recomputed_values").unwrap();
    assert_eq!(
        rec_710_sm
            .get("separation_residual")
            .and_then(JsonValue::as_str),
        Some("-1/2000")
    );
    assert_eq!(
        rec_710_sm
            .get("cell_worst_case_position_error_lb")
            .and_then(JsonValue::as_str),
        Some("1/500")
    );

    // (c) {1, 2}, U = 3/4, open-lower (5/16, 1/2] (rep 3/8 -> rep_lb 1/3, cell_lb 0)
    //     and small-margin closed [321/1024, 1/2] (5/16 + 1/1024 -> cell_lb 1/128).
    let eps_rep_3_8 = AliasBundleSpec {
        gains: &["1", "2"],
        bound: "3/4",
        error: "3/8",
        arrival: "1",
        merged: false,
        gain_a: "1",
        gain_b: "2",
        reason: "observation-overlap",
        probe: "5/8",
        shared_reading: "15/16",
    };
    let (b_eps_open_lo, q_eps_open_lo) = build_alias_bundle_with_domain(
        &eps_rep_3_8,
        domain_json(
            READING_ERROR_INTERVAL_CHART,
            ["5", "16"],
            ["1", "2"],
            [false, true],
        ),
    );
    let (_, row_eol) = run_cli("eps-open-lo-5-16", &b_eps_open_lo, &q_eps_open_lo, true);
    assert_eq!(
        row_eol
            .get("recomputed_values")
            .unwrap()
            .get("cell_worst_case_position_error_lb")
            .and_then(JsonValue::as_str),
        Some("0")
    );

    let (b_eps_sm, q_eps_sm) = build_alias_bundle_with_domain(
        &eps_rep_3_8,
        domain_json(
            READING_ERROR_INTERVAL_CHART,
            ["321", "1024"],
            ["1", "2"],
            [true, true],
        ),
    );
    let (_, row_esm) = run_cli("eps-small-margin-321", &b_eps_sm, &q_eps_sm, true);
    assert_eq!(
        row_esm
            .get("recomputed_values")
            .unwrap()
            .get("cell_worst_case_position_error_lb")
            .and_then(JsonValue::as_str),
        Some("1/128")
    );

    // 3. Fully re-sealed tamper matrix (valid query/blake3/merkle_root, broken interval math)
    //    MUST fail offline `frob-verify` with exit code 3 and exact refusal rules.
    let mut bad_shared_at_lo = eps_rep_3_8;
    bad_shared_at_lo.shared_reading = "1";
    let tampers: [TamperCase; 9] = [
        (
            "tamper-u-3-4-widen-1-1000",
            build_alias_bundle_with_domain(
                &AliasBundleSpec {
                    gains: &["3/4", "1"],
                    bound: "7/12",
                    error: "0",
                    arrival: "1",
                    merged: false,
                    gain_a: "3/4",
                    gain_b: "1",
                    reason: "empty-probe-intersection",
                    probe: "0",
                    shared_reading: "0",
                },
                domain_json(
                    COMMAND_BOUND_INTERVAL_CHART,
                    ["1", "2"],
                    ["2003", "3000"],
                    [true, false],
                ),
            ),
            RuleId::AliasPairCheckFailed,
        ),
        (
            "tamper-u-7-10-widen-1-1000",
            build_alias_bundle_with_domain(
                &AliasBundleSpec {
                    gains: &["1", "2"],
                    bound: "3/5",
                    error: "3/10",
                    arrival: "1",
                    merged: false,
                    gain_a: "1",
                    gain_b: "2",
                    reason: "observation-overlap",
                    probe: "3/5",
                    shared_reading: "9/10",
                },
                domain_json(
                    COMMAND_BOUND_INTERVAL_CHART,
                    ["1", "2"],
                    ["701", "1000"],
                    [true, false],
                ),
            ),
            RuleId::AliasPairCheckFailed,
        ),
        (
            "tamper-eps-shrink-closed-1-1024",
            build_alias_bundle_with_domain(
                &eps_rep_3_8,
                domain_json(
                    READING_ERROR_INTERVAL_CHART,
                    ["319", "1024"],
                    ["1", "2"],
                    [true, true],
                ),
            ),
            RuleId::AliasPairCheckFailed,
        ),
        (
            "tamper-eps-shrink-open-1-1024",
            build_alias_bundle_with_domain(
                &eps_rep_3_8,
                domain_json(
                    READING_ERROR_INTERVAL_CHART,
                    ["319", "1024"],
                    ["1", "2"],
                    [false, true],
                ),
            ),
            RuleId::AliasPairCheckFailed,
        ),
        (
            "tamper-splice-3-5-onto-7-10",
            build_alias_bundle_with_domain(
                &AliasBundleSpec {
                    gains: &["1", "2"],
                    bound: "3/5",
                    error: "3/10",
                    arrival: "1",
                    merged: false,
                    gain_a: "1",
                    gain_b: "2",
                    reason: "observation-overlap",
                    probe: "11/20",
                    shared_reading: "33/40",
                },
                domain_json(
                    COMMAND_BOUND_INTERVAL_CHART,
                    ["1", "2"],
                    ["7", "10"],
                    [true, false],
                ),
            ),
            RuleId::AliasPairCheckFailed,
        ),
        (
            "tamper-shared-valid-rep-only",
            build_alias_bundle_with_domain(
                &bad_shared_at_lo,
                domain_json(
                    READING_ERROR_INTERVAL_CHART,
                    ["5", "16"],
                    ["1", "2"],
                    [true, true],
                ),
            ),
            RuleId::AliasPairCheckFailed,
        ),
        (
            "tamper-u-below-half",
            build_alias_bundle_with_domain(
                &AliasBundleSpec {
                    gains: &["3/4", "1"],
                    bound: "7/12",
                    error: "0",
                    arrival: "1",
                    merged: false,
                    gain_a: "3/4",
                    gain_b: "1",
                    reason: "empty-probe-intersection",
                    probe: "0",
                    shared_reading: "0",
                },
                domain_json(
                    COMMAND_BOUND_INTERVAL_CHART,
                    ["499", "1000"],
                    ["2", "3"],
                    [true, false],
                ),
            ),
            RuleId::KindOutOfScope,
        ),
        (
            "tamper-u-above-one",
            build_alias_bundle_with_domain(
                &eps_rep_3_8,
                domain_json(
                    COMMAND_BOUND_INTERVAL_CHART,
                    ["1", "2"],
                    ["1001", "1000"],
                    [true, true],
                ),
            ),
            RuleId::KindOutOfScope,
        ),
        (
            "tamper-swap-chart-to-eps",
            build_alias_bundle_with_domain(
                &AliasBundleSpec {
                    gains: &["1", "2"],
                    bound: "3/5",
                    error: "3/10",
                    arrival: "1",
                    merged: false,
                    gain_a: "1",
                    gain_b: "2",
                    reason: "observation-overlap",
                    probe: "11/20",
                    shared_reading: "33/40",
                },
                domain_json(
                    READING_ERROR_INTERVAL_CHART,
                    ["1", "2"],
                    ["3", "5"],
                    [true, true],
                ),
            ),
            RuleId::AliasPairCheckFailed,
        ),
    ];
    for (name, (b, q), expected_rule) in tampers {
        let (code, row) = run_cli(name, &b, &q, false);
        assert_eq!(code, Some(3), "{name} must exit 3: {row:?}");
        assert_eq!(
            row.get("rule").and_then(JsonValue::as_str),
            Some(expected_rule.as_str()),
            "{name}: {row:?}"
        );
    }

    // 4. Offering a point-only fixed query against a genuine interval bundle MUST reject.
    let (code_q, row_q) = run_cli(
        "tamper-fixed-query-on-interval",
        &b_eps_open_lo,
        &q_pt,
        false,
    );
    assert_eq!(code_q, Some(3));
    assert_eq!(
        row_q.get("rule").and_then(JsonValue::as_str),
        Some(RuleId::QueryDomain.as_str())
    );
}
