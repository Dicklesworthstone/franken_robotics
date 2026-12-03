//! Worked-card golden tests for `GB-08`: what an unresolved mission does to the
//! ten-fold ratio (`R <= 1/q`, Appendix E.2, §2.1, BET-13, KA-009).
//!
//! Lane A: pure `frob-cert` exact rational arithmetic directly from card inputs.
//! Lane B: `frob_conformance::thesis::{restricted_mean, restricted_mean_ratio, completion_cap}`
//!         over synthesized per-mission records.
//! Property test: 10,000 deterministic synthetic strata confirming `R <= 1/q`.
//! Controls: resolved-only mean, dropped unresolved missions exceeding cap, and undeclared median estimator.

use frob_cert::rational::Rational;
use frob_conformance::cards::{
    CARDS_DIR_REL, Card, Exact, check, default_repo_root, load_from_path,
};
use frob_conformance::thesis::{
    CODE_CLAIM_EXCEEDS_CEILING, CODE_DISQUALIFIED, CODE_UNDECLARED_ESTIMATOR, MissionTime, Q,
    RmtOutcome, check_speed_claim, completion_cap, q_int, q_ratio, q_ratio_u64, restricted_mean,
    restricted_mean_ratio, validate_ratio_estimator,
};

fn load_gb08() -> Card {
    let path = default_repo_root().join(CARDS_DIR_REL).join("GB-08.toml");
    load_from_path(&path).expect("registries/cards/GB-08.toml must load and validate cleanly")
}

fn input_rat(card: &Card, name: &str) -> Q {
    let q = card
        .inputs
        .iter()
        .find(|inp| inp.name == name)
        .unwrap_or_else(|| panic!("missing GB-08 input `{name}`"));
    match &q.value {
        Exact::Rational(r) => r.clone(),
        other => panic!("expected rational for GB-08 input `{name}`, got {other:?}"),
    }
}

fn assert_golden(card: &Card, name: &str, value: Q) {
    let res = check(card, name, Exact::Rational(value));
    assert!(
        res.passed,
        "GB-08 output `{name}` failed golden check: {res:?}"
    );
}

/// Exact Lane A formula: `RMT = (1 - q) * t_bar + q * H`.
fn lane_a_rmt(q: &Q, t_bar: &Q, h: &Q) -> Q {
    let one = Rational::one();
    let resolved_share = one.sub(q).expect("1 - q");
    let resolved_part = resolved_share.mul(t_bar).expect("(1 - q) * t_bar");
    let miss_part = q.mul(h).expect("q * H");
    resolved_part.add(&miss_part).expect("RMT sum")
}

/// Synthesize `n` mission records: `n - unresolved` resolved at `t_resolved`,
/// plus `unresolved` failed/unresolved records.
fn make_arm(n: usize, unresolved: usize, t_resolved: &Q) -> Vec<MissionTime> {
    assert!(unresolved <= n);
    let mut recs = Vec::with_capacity(n);
    for _ in 0..(n - unresolved) {
        recs.push(MissionTime {
            resolved: true,
            time: t_resolved.clone(),
            false_certificate: false,
        });
    }
    for _ in 0..unresolved {
        recs.push(MissionTime {
            resolved: false,
            time: Rational::zero(),
            false_certificate: false,
        });
    }
    recs
}

/// Deterministic 64-bit SplitMix PRNG (pure D0, zero external crates).
struct SplitMix64 {
    state: u64,
}

impl SplitMix64 {
    const fn new(seed: u64) -> Self {
        Self { state: seed }
    }

    fn next_u64(&mut self) -> u64 {
        self.state = self.state.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.state;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    fn range_u64(&mut self, lo: u64, hi_inclusive: u64) -> u64 {
        let span = hi_inclusive - lo + 1;
        lo + (self.next_u64() % span)
    }
}

#[test]
fn gb_08_reference() {
    let card = load_gb08();
    assert_eq!(card.id.as_str(), "GB-08");
    assert_eq!(card.outputs.len(), 10, "GB-08 must hold all ten outputs");
    assert!(card.citable(), "illustrative-only GB-08 must be citable");
    assert!(!card.intuition.trim().is_empty());
    assert!(!card.assumptions.is_empty());
    assert!(!card.flip.is_empty());
    assert_eq!(card.controls.len(), 3);

    let h = input_rat(&card, "deadline_h");
    let q_cand = input_rat(&card, "q_candidate");
    let t_cand = input_rat(&card, "t_candidate");
    let q_ra = input_rat(&card, "q_rival_a");
    let t_ra = input_rat(&card, "t_rival_a");
    let q_rb = input_rat(&card, "q_rival_b");
    let q_cov = input_rat(&card, "q_three_more_points");
    let t_half = input_rat(&card, "t_halved");
    let target_r = input_rat(&card, "target_ratio");

    // 1. RMT candidate = 0.88 * 0.5 + 0.12 * 8 = 0.44 + 0.96 = 1.40 = 7/5 h.
    let rmt_cand = lane_a_rmt(&q_cand, &t_cand, &h);
    assert_eq!(rmt_cand, q_ratio(7, 5).expect("7/5"));
    assert_golden(&card, "rmt_candidate", rmt_cand.clone());

    // 2. RMT rival A = 0.5 * 5 + 0.5 * 8 = 6.5 = 13/2 h.
    let rmt_ra = lane_a_rmt(&q_ra, &t_ra, &h);
    assert_eq!(rmt_ra, q_ratio(13, 2).expect("13/2"));
    assert_golden(&card, "rmt_rival_a", rmt_ra.clone());

    // 3. R against rival A = (13/2) / (7/5) = 65/14.
    let ratio_ra = rmt_ra.div(&rmt_cand).expect("ratio A");
    assert_eq!(ratio_ra, q_ratio(65, 14).expect("65/14"));
    assert_golden(&card, "ratio_against_rival_a", ratio_ra.clone());

    // 4. RMT rival B = 8 h (resolves nothing).
    let rmt_rb = lane_a_rmt(&q_rb, &Rational::zero(), &h);
    assert_eq!(rmt_rb, q_int(8));
    assert_golden(&card, "rmt_rival_b", rmt_rb.clone());

    // 5. R against rival B = 8 / (7/5) = 40/7.
    let ratio_rb = rmt_rb.div(&rmt_cand).expect("ratio B");
    assert_eq!(ratio_rb, q_ratio(40, 7).expect("40/7"));
    assert_golden(&card, "ratio_against_rival_b", ratio_rb);

    // 6. Cap 1/q = 1 / (12/100) = 25/3.
    let cap = q_cand.recip().expect("1/q");
    assert_eq!(cap, q_ratio(25, 3).expect("25/3"));
    assert_golden(&card, "completion_cap", cap);

    // 7. Share of RMT that is misses = (0.12 * 8) / 1.40 = 0.96 / 1.40 = 24/35.
    let miss_contrib = q_cand.mul(&h).expect("0.12 * 8");
    assert_eq!(miss_contrib, q_ratio(24, 25).expect("0.96"));
    let miss_share = miss_contrib.div(&rmt_cand).expect("miss share");
    assert_eq!(miss_share, q_ratio(24, 35).expect("24/35"));
    assert_golden(&card, "miss_share_of_rmt", miss_share);

    // 8. Three more points of coverage (q = 0.09, t_bar = 0.5 h) -> 47/40 = 1.175 h.
    let rmt_cov = lane_a_rmt(&q_cov, &t_cand, &h);
    assert_eq!(rmt_cov, q_ratio(47, 40).expect("47/40"));
    assert_golden(&card, "rmt_three_more_points_coverage", rmt_cov.clone());

    // 9. Halving the solve time (q = 0.12, t_bar = 0.25 h) -> 59/50 = 1.18 h.
    let rmt_half = lane_a_rmt(&q_cand, &t_half, &h);
    assert_eq!(rmt_half, q_ratio(59, 50).expect("59/50"));
    assert_golden(&card, "rmt_halved_solve_time", rmt_half.clone());
    assert!(
        rmt_cov < rmt_half,
        "3 points of coverage (1.175 h) must beat halving solve time (1.18 h)"
    );

    // 10. q for R = 10 against rival B at t_bar = 0.5 h: (H/10 - t_bar) / (H - t_bar) = 1/25.
    let target_rmt = h.div(&target_r).expect("H / 10");
    let num = target_rmt.sub(&t_cand).expect("0.8 - 0.5");
    let den = h.sub(&t_cand).expect("8 - 0.5");
    let q_tenfold = num.div(&den).expect("q for R = 10");
    assert_eq!(q_tenfold, q_ratio(1, 25).expect("1/25"));
    assert_golden(&card, "q_for_tenfold_against_rival_b", q_tenfold);

    // Metamorphic relation (KA-009): scaling every time and H by any positive factor leaves R unchanged.
    for &(sn, sd) in &[(3i64, 1i64), (1, 4), (60, 1), (3600, 1), (7, 13)] {
        let scale = q_ratio(sn, sd).expect("scale");
        let sh = h.mul(&scale).expect("scaled H");
        let st_c = t_cand.mul(&scale).expect("scaled t_cand");
        let st_ra = t_ra.mul(&scale).expect("scaled t_ra");
        let s_rmt_c = lane_a_rmt(&q_cand, &st_c, &sh);
        let s_rmt_ra = lane_a_rmt(&q_ra, &st_ra, &sh);
        let s_ratio_ra = s_rmt_ra.div(&s_rmt_c).expect("scaled ratio");
        assert_eq!(
            s_ratio_ra, ratio_ra,
            "scaling times and deadline by {sn}/{sd} must leave R unchanged"
        );
    }
}

#[test]
fn gb_08_mechanism() {
    let card = load_gb08();
    let h = input_rat(&card, "deadline_h");
    let t_cand = input_rat(&card, "t_candidate");
    let t_ra = input_rat(&card, "t_rival_a");
    let t_half = input_rat(&card, "t_halved");

    // 100 synthesized records per arm:
    // candidate: 88 at 0.5 h + 12 unresolved; rival A: 50 at 5 h + 50 unresolved; rival B: 100 unresolved.
    let cand_records = make_arm(100, 12, &t_cand);
    let rival_a_records = make_arm(100, 50, &t_ra);
    let rival_b_records = make_arm(100, 100, &Rational::zero());

    let cand_out = restricted_mean(&cand_records, &h).expect("candidate RMT");
    let rival_a_out = restricted_mean(&rival_a_records, &h).expect("rival A RMT");
    let rival_b_out = restricted_mean(&rival_b_records, &h).expect("rival B RMT");

    let RmtOutcome::Valid(ref cand_rmt) = cand_out else {
        panic!("expected valid candidate RMT, got {cand_out:?}");
    };
    let RmtOutcome::Valid(ref ra_rmt) = rival_a_out else {
        panic!("expected valid rival A RMT, got {rival_a_out:?}");
    };
    let RmtOutcome::Valid(ref rb_rmt) = rival_b_out else {
        panic!("expected valid rival B RMT, got {rival_b_out:?}");
    };

    assert_eq!(cand_rmt.n, 100);
    assert_eq!(cand_rmt.unresolved, 12);
    assert_eq!(cand_rmt.q, q_ratio(3, 25).expect("12/100"));
    assert_golden(&card, "rmt_candidate", cand_rmt.rmt.clone());
    assert_golden(&card, "rmt_rival_a", ra_rmt.rmt.clone());
    assert_golden(&card, "rmt_rival_b", rb_rmt.rmt.clone());

    let ratio_a = restricted_mean_ratio(&rival_a_out, &cand_out).expect("R vs rival A");
    let ratio_b = restricted_mean_ratio(&rival_b_out, &cand_out).expect("R vs rival B");
    let cap = completion_cap(&cand_rmt.q).expect("1/q");

    assert_golden(&card, "ratio_against_rival_a", ratio_a.clone());
    assert_golden(&card, "ratio_against_rival_b", ratio_b.clone());
    assert_golden(&card, "completion_cap", cap.clone());
    check_speed_claim(&ratio_a, &cap).expect("honest ratio A <= completion cap");
    check_speed_claim(&ratio_b, &cap).expect("honest ratio B <= completion cap");

    // Miss share of candidate RMT from mechanism outputs: (q * H) / RMT.
    let miss_share = cand_rmt
        .q
        .mul(&h)
        .expect("q * H")
        .div(&cand_rmt.rmt)
        .expect("miss share");
    assert_golden(&card, "miss_share_of_rmt", miss_share);

    // Three more points of coverage (91 resolved at 0.5 h, 9 unresolved) and halved solve time (88 at 0.25 h, 12 unresolved).
    let cov_out = restricted_mean(&make_arm(100, 9, &t_cand), &h).expect("cov arm");
    let half_out = restricted_mean(&make_arm(100, 12, &t_half), &h).expect("half arm");
    let RmtOutcome::Valid(cov_rmt) = cov_out else {
        panic!("expected valid cov RMT");
    };
    let RmtOutcome::Valid(half_rmt) = half_out else {
        panic!("expected valid half RMT");
    };
    assert_golden(&card, "rmt_three_more_points_coverage", cov_rmt.rmt);
    assert_golden(&card, "rmt_halved_solve_time", half_rmt.rmt);

    // 4% unresolved at t_bar = 0.5 h reaches R = 10 exactly against rival B.
    let tenfold_arm = make_arm(100, 4, &t_cand);
    let tenfold_out = restricted_mean(&tenfold_arm, &h).expect("4% arm");
    let RmtOutcome::Valid(ref tf_rmt) = tenfold_out else {
        panic!("expected valid 4% RMT");
    };
    assert_golden(&card, "q_for_tenfold_against_rival_b", tf_rmt.q.clone());
    let ratio_tf = restricted_mean_ratio(&rival_b_out, &tenfold_out).expect("ratio at q=4%");
    assert_eq!(
        ratio_tf,
        q_int(10),
        "q = 4% at 0.5 h vs rival B must give R = 10 exactly"
    );

    // Clamping rule: a resolved record with T > H is clamped to H and counted as unresolved.
    let mut late_records = make_arm(100, 11, &t_cand);
    late_records.push(MissionTime {
        resolved: true,
        time: q_int(12), // 12 h > H = 8 h
        false_certificate: false,
    });
    // Replace one resolved record so length stays 100 (88 on-time + 11 failed + 1 late > H = 12 unresolved).
    late_records.remove(0);
    assert_eq!(late_records.len(), 100);
    let late_out = restricted_mean(&late_records, &h).expect("late clamped arm");
    assert_eq!(
        late_out, cand_out,
        "a resolved mission with T > H must clamp to H and count as a miss"
    );

    // Disqualification rule: one resolved record with a false certificate makes the arm disqualified and R undefined.
    let mut bad_cert_records = cand_records;
    bad_cert_records[0].false_certificate = true;
    let disq = restricted_mean(&bad_cert_records, &h).expect("disqualified arm outcome");
    assert_eq!(
        disq,
        RmtOutcome::Disqualified {
            false_certificates: 1,
            n: 100,
        }
    );
    let ratio_err = restricted_mean_ratio(&rival_a_out, &disq)
        .expect_err("ratio against a disqualified arm must be undefined/refused");
    assert_eq!(ratio_err.code, CODE_DISQUALIFIED);
}

#[test]
fn gb_08_bound_property() {
    // Property test over 10,000 deterministic synthetic strata: R <= 1/q for every stratum
    // with random q in (0, 1], random times in [0, H] (plus occasional T > H clamped), any rival.
    let mut rng = SplitMix64::new(0x6B08_5EED_2026_0008);

    for trial in 0..10_000u32 {
        let h_num = rng.range_u64(1, 240);
        let h_den = rng.range_u64(1, 12);
        let h = q_ratio_u64(h_num, h_den).expect("H");

        let n = rng.range_u64(1, 25) as usize;
        let cand_unresolved = rng.range_u64(1, n as u64) as usize; // ensures q in (0, 1]
        let rival_unresolved = rng.range_u64(0, n as u64) as usize;

        let mut cand_recs = Vec::with_capacity(n);
        for i in 0..n {
            if i < cand_unresolved {
                let is_late = (rng.next_u64() & 1) == 0;
                let time = if is_late {
                    // T > H -> clamped to H and counted unresolved.
                    let extra = q_ratio_u64(rng.range_u64(1, 20), 10).expect("extra");
                    h.add(&extra).expect("H + extra")
                } else {
                    Rational::zero()
                };
                cand_recs.push(MissionTime {
                    resolved: is_late,
                    time,
                    false_certificate: false,
                });
            } else {
                let frac = q_ratio_u64(rng.range_u64(0, 1000), 1000).expect("frac");
                let time = h.mul(&frac).expect("time in [0, H]");
                cand_recs.push(MissionTime {
                    resolved: true,
                    time,
                    false_certificate: false,
                });
            }
        }

        let mut rival_recs = Vec::with_capacity(n);
        for i in 0..n {
            if i < rival_unresolved {
                rival_recs.push(MissionTime {
                    resolved: false,
                    time: Rational::zero(),
                    false_certificate: false,
                });
            } else {
                let frac = q_ratio_u64(rng.range_u64(0, 1000), 1000).expect("frac");
                let time = h.mul(&frac).expect("time in [0, H]");
                rival_recs.push(MissionTime {
                    resolved: true,
                    time,
                    false_certificate: false,
                });
            }
        }

        let cand_out = restricted_mean(&cand_recs, &h).expect("cand RMT");
        let rival_out = restricted_mean(&rival_recs, &h).expect("rival RMT");
        let RmtOutcome::Valid(ref cand_rmt) = cand_out else {
            panic!("synthetic trial {trial} must be valid");
        };
        assert_eq!(cand_rmt.unresolved, cand_unresolved as u64);

        let ratio = restricted_mean_ratio(&rival_out, &cand_out).expect("ratio");
        let cap = completion_cap(&cand_rmt.q).expect("1/q");

        assert!(
            ratio <= cap,
            "trial {trial}: R ({ratio}) exceeded completion cap 1/q ({cap}) for q={}",
            cand_rmt.q
        );
        if ratio.is_positive() {
            check_speed_claim(&ratio, &cap)
                .unwrap_or_else(|e| panic!("trial {trial}: valid ratio refused by cap: {e}"));
        }
    }
}

#[test]
fn gb_08_no_tenfold_when_rival_fast() {
    let h = q_int(8);
    // Rival resolves 90% at mean 0.6 h (90 at 3/5 h + 10 unresolved at 8 h) -> RMT_rival = 1.34 h = 67/50 h.
    let t_rival = q_ratio(3, 5).expect("0.6 h");
    let rival_records = make_arm(100, 10, &t_rival);
    let rival_out = restricted_mean(&rival_records, &h).expect("fast rival RMT");
    let RmtOutcome::Valid(ref rival_rmt) = rival_out else {
        panic!("expected valid fast rival RMT");
    };
    let expected_rival_rmt = q_ratio(67, 50).expect("1.34 h");
    assert_eq!(
        rival_rmt.rmt, expected_rival_rmt,
        "90% resolved at 0.6 h with H = 8 h must give RMT_rival = 1.34 h"
    );

    // Candidate with RMT = 0.134 h = 67/500 h gives R == 10 exactly.
    let exact_threshold_cand = make_arm(100, 0, &q_ratio(67, 500).expect("0.134 h"));
    let exact_out = restricted_mean(&exact_threshold_cand, &h).expect("exact 0.134 h arm");
    let exact_ratio = restricted_mean_ratio(&rival_out, &exact_out).expect("exact ratio");
    assert_eq!(
        exact_ratio,
        q_int(10),
        "RMT_cand = 0.134 h against RMT_rival = 1.34 h must yield R = 10 exactly"
    );

    // Every candidate with RMT > 0.134 h yields R < 10.
    let ten = q_int(10);
    for &(num, den) in &[(135, 1000), (1, 5), (1, 4), (1, 2), (7, 5)] {
        let cand_t = q_ratio(num, den).expect("cand time");
        let cand_out = restricted_mean(&make_arm(100, 0, &cand_t), &h).expect("cand arm");
        let r = restricted_mean_ratio(&rival_out, &cand_out).expect("ratio");
        assert!(
            r < ten,
            "candidate RMT {num}/{den} > 0.134 h must give R < 10, got {r}"
        );
    }

    // Even a zero-solve-time candidate with just 2% misses (q = 0.02 -> RMT = 0.16 h > 0.134 h) cannot reach 10x.
    let two_pct_miss = restricted_mean(&make_arm(100, 2, &Rational::zero()), &h).expect("2% miss");
    let r_miss = restricted_mean_ratio(&rival_out, &two_pct_miss).expect("ratio");
    assert!(
        r_miss < ten,
        "even 2% misses at 0 solve time (RMT = 0.16 h) must have R < 10 against 1.34 h rival, got {r_miss}"
    );
}

#[test]
fn gb_08_controls() {
    let card = load_gb08();
    let h = input_rat(&card, "deadline_h");
    let q_cand = input_rat(&card, "q_candidate");
    let t_cand = input_rat(&card, "t_candidate");
    let t_ra = input_rat(&card, "t_rival_a");

    // Control (a): mean over resolved missions only (0.5 h against 5 h -> ratio 10) misses 65/14 (4.64...).
    let resolved_only_ratio = t_ra.div(&t_cand).expect("5 / 0.5");
    assert_eq!(resolved_only_ratio, q_int(10));
    let chk_a = check(
        &card,
        "ratio_against_rival_a",
        Exact::Rational(resolved_only_ratio.clone()),
    );
    assert!(
        !chk_a.passed,
        "resolved-only ratio 10 must fail golden 65/14 check"
    );
    let est_err_a = validate_ratio_estimator("resolved_mean")
        .expect_err("resolved-only mean must be refused as undeclared estimator");
    assert_eq!(est_err_a.code, CODE_UNDECLARED_ESTIMATOR);

    // Control (b): unresolved missions dropped from candidate (0.88 * 0.5 = 0.44 h against rival A's 6.5 h)
    // yields ratio 325/22 ≈ 14.77, which exceeds completion cap 25/3 ≈ 8.33 and is refused by check_speed_claim.
    let cand_dropped_rmt = Rational::one()
        .sub(&q_cand)
        .expect("0.88")
        .mul(&t_cand)
        .expect("0.44 h");
    assert_eq!(cand_dropped_rmt, q_ratio(11, 25).expect("0.44"));
    let rival_a_rmt = lane_a_rmt(&input_rat(&card, "q_rival_a"), &t_ra, &h);
    let dropped_ratio = rival_a_rmt
        .div(&cand_dropped_rmt)
        .expect("6.5 / 0.44 = 325/22");
    assert_eq!(dropped_ratio, q_ratio(325, 22).expect("325/22"));
    let cap = completion_cap(&q_cand).expect("25/3");
    assert!(
        dropped_ratio > cap,
        "dropped-unresolved ratio ({dropped_ratio}) must exceed cap ({cap})"
    );
    let cap_err = check_speed_claim(&dropped_ratio, &cap)
        .expect_err("ratio exceeding 1/q must be refused by bound check");
    assert_eq!(cap_err.code, CODE_CLAIM_EXCEEDS_CEILING);

    // Control (c): median-based ratio is rejected as an undeclared estimator (and misses golden 65/14).
    // Candidate has 88 missions at 0.5 h and 12 at 8 h -> median = 0.5 h.
    // Rival A has 50 missions at 5 h and 50 at 8 h -> median = (5 + 8)/2 = 6.5 h -> ratio = 13.
    let median_err = validate_ratio_estimator("median")
        .expect_err("median estimator must be rejected as undeclared");
    assert_eq!(median_err.code, CODE_UNDECLARED_ESTIMATOR);
    let median_ratio = q_ratio(13, 2).expect("6.5").div(&t_cand).expect("13");
    assert_eq!(median_ratio, q_int(13));
    assert!(
        !check(
            &card,
            "ratio_against_rival_a",
            Exact::Rational(median_ratio)
        )
        .passed,
        "median ratio 13 must not match golden 65/14"
    );

    // Positive check: declared estimator `restricted_mean` / `rmt` is accepted.
    validate_ratio_estimator("restricted_mean").expect("restricted_mean must be accepted");
    validate_ratio_estimator("rmt").expect("rmt must be accepted");
}
