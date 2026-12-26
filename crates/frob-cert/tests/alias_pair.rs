//! Independent std-only `frob-cert` tests for the `alias-pair` v1 docking exclusion checker.
//! Verifies all four valid exclusion reasons and rejects 20+ single-field mutations.

use frob_cert::Verdict;
use frob_cert::audit_bytes_with_query;
use frob_cert::blake3;
use frob_cert::json::{JsonValue, parse_canonical, serialize_canonical};
use frob_cert::limits::{COMPILED_LIMITS, Limits, RULE_LIMITS_EXCEEDED};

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

fn build_alias_bundle(spec: &AliasBundleSpec<'_>) -> (Vec<u8>, Vec<u8>) {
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

    let domain = JsonValue::Obj(vec![
        (
            "cell".into(),
            JsonValue::Obj(vec![
                (
                    "closed".into(),
                    JsonValue::Arr(vec![JsonValue::Bool(true), JsonValue::Bool(true)]),
                ),
                (
                    "hi".into(),
                    JsonValue::Arr(vec![JsonValue::Str("0".into()), JsonValue::Str("1".into())]),
                ),
                (
                    "lo".into(),
                    JsonValue::Arr(vec![JsonValue::Str("0".into()), JsonValue::Str("1".into())]),
                ),
            ]),
        ),
        (
            "chart".into(),
            JsonValue::Str("fixed three-tick docking design".into()),
        ),
    ]);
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
