//! Worked-card golden tests for `GB-09`: which single strategy can reach ten-fold:
//! three ceilings, none of which does (Appendix E.2, E.7 row 2, §2.2, §2.3, §36.4,
//! KA-010, KA-013, KA-818).
//!
//! Lane A: pure `frob-cert` exact rational arithmetic directly from card inputs.
//! Lane B: `frob_conformance::thesis` ceiling calculators and flat `PhaseLedger` evaluator
//!         (`ceilings`), verifying binding quantity names (`step share`, `agent latency`,
//!         `cheap rung`) and exact equality against every golden.
//! Controls: 7.8 printed from rounded share 0.87 (E7-2), multiplying ceilings (a) and (c) // stale-as-control: E7-2
//!           across a shared denominator, and a phase ledger with a missing phase.

use std::fs;

use frob_cert::rational::Rational;
use frob_conformance::cards::{
    CARDS_DIR_REL, Card, CardErrorKind, Exact, InputTag, check, default_repo_root, load_from_path,
    parse_card_bytes,
};
use frob_conformance::thesis::report::{CODE_PHASE_SUM_MISMATCH, ReportError};
use frob_conformance::thesis::{
    CODE_COMPOSE_REMOVED_WORK, Lever, PhaseLedger, Q, Speedup, ceilings, compose,
    compute_per_decision, max_trained_fraction, q_int, q_ratio, step_share_ceiling, turn_cap,
};

fn load_gb09() -> Card {
    let path = default_repo_root().join(CARDS_DIR_REL).join("GB-09.toml");
    load_from_path(&path).expect("registries/cards/GB-09.toml must load and validate cleanly")
}

fn input_rat(card: &Card, name: &str) -> Q {
    let q = card
        .inputs
        .iter()
        .find(|inp| inp.name == name)
        .unwrap_or_else(|| panic!("missing GB-09 input `{name}`"));
    match &q.value {
        Exact::Rational(r) => r.clone(),
        other => panic!("expected rational for GB-09 input `{name}`, got {other:?}"),
    }
}

fn assert_golden(card: &Card, name: &str, value: Q) {
    let res = check(card, name, Exact::Rational(value));
    assert!(
        res.passed,
        "GB-09 output `{name}` failed golden check: {res:?}"
    );
}

#[test]
fn gb_09_reference() {
    let card = load_gb09();
    assert_eq!(card.id.as_str(), "GB-09");
    assert_eq!(
        card.outputs.len(),
        13,
        "GB-09 must hold all 13 exact rational scalar outputs (11 table rows with two lo/hi pairs)"
    );
    assert_eq!(card.controls.len(), 3);

    // AC1: all six FACT inputs carry source IDs and reread = pending -> citable = false.
    assert!(
        !card.citable(),
        "GB-09 has reread=pending FACT inputs so citable must be false"
    );
    let fact_names: Vec<&str> = card
        .inputs
        .iter()
        .filter(|i| i.tag == InputTag::Fact)
        .map(|i| {
            assert!(
                i.source
                    .as_deref()
                    .is_some_and(|s| s.starts_with("SRC-PUB-")),
                "FACT input `{}` must cite a SRC-PUB-* source row",
                i.name
            );
            assert_eq!(
                i.reread.as_deref(),
                Some("pending"),
                "FACT input `{}` must carry reread = pending",
                i.name
            );
            i.name.as_str()
        })
        .collect();
    assert_eq!(
        fact_names,
        vec![
            "stack1_step_rate",
            "stack1_step_infer_rate",
            "stack1_train_rate",
            "stack2_full_step_rate",
            "stack2_physics_rate",
            "published_train_time",
        ]
    );

    // Verify every cited SRC-PUB-* exists in registries/sources.toml.
    let sources_text = fs::read_to_string(default_repo_root().join("registries/sources.toml"))
        .expect("read registries/sources.toml");
    for inp in card.inputs.iter().filter(|i| i.tag == InputTag::Fact) {
        let src = inp.source.as_deref().expect("FACT source");
        let needle = format!("id = \"{src}\"");
        assert!(
            sources_text.contains(&needle),
            "GB-09 FACT input `{}` cites `{src}` which is absent from registries/sources.toml",
            inp.name
        );
    }

    // Verify marked-lines rule: every line of GB-09.toml printing `7.8` carries `# stale-as-control: E7-2`. // stale-as-control: E7-2
    let raw_toml = fs::read_to_string(default_repo_root().join(CARDS_DIR_REL).join("GB-09.toml"))
        .expect("read GB-09.toml");
    let stale_78 = "7.8"; // stale-as-control: E7-2
    for (idx, line) in raw_toml.lines().enumerate() {
        if line.contains(stale_78) {
            assert!(
                line.contains("# stale-as-control: E7-2"),
                "GB-09.toml line {} contains {stale_78} without `# stale-as-control: E7-2`: {line}",
                idx + 1
            );
        }
    }

    let r_step1 = input_rat(&card, "stack1_step_rate");
    let r_train1 = input_rat(&card, "stack1_train_rate");
    let s1_rounded = input_rat(&card, "s_first_stack_rounded");
    let r_full2 = input_rat(&card, "stack2_full_step_rate");
    let r_phys2 = input_rat(&card, "stack2_physics_rate");
    let c_pub = input_rat(&card, "published_train_time");
    let c_illus = input_rat(&card, "illustrative_cycle_c");
    let t_lo = input_rat(&card, "agent_latency_lo");
    let t_hi = input_rat(&card, "agent_latency_hi");
    let cheap_38 = input_rat(&card, "cheap_rung_c");
    let cheap_10 = input_rat(&card, "cheap_rung_c_alt");
    let ten = input_rat(&card, "target_ratio");
    let one = Rational::one();

    // 1. s, first stack = 82,000 / 94,000 = 41/47.
    let s1 = r_train1.div(&r_step1).expect("82/94");
    assert_eq!(s1, q_ratio(41, 47).expect("41/47"));
    assert_golden(&card, "s_first_stack", s1.clone());

    // 2. Ceiling (a) from rounded share 0.87: 1 / (1 - 87/100) = 100/13 (printed 7.7).
    let ceil_a_rounded = one
        .sub(&s1_rounded)
        .expect("1 - 0.87")
        .recip()
        .expect("100/13");
    assert_eq!(ceil_a_rounded, q_ratio(100, 13).expect("100/13"));
    assert_golden(&card, "ceiling_a_from_rounded_share", ceil_a_rounded);

    // 3. Ceiling (a) from unrounded share 82/94: 1 / (1 - 41/47) = 47/6 (printed 7.8). // stale-as-control: E7-2
    let ceil_a_unrounded = one.sub(&s1).expect("1 - 41/47").recip().expect("47/6");
    assert_eq!(ceil_a_unrounded, q_ratio(47, 6).expect("47/6"));
    assert_golden(&card, "ceiling_a_from_unrounded_share", ceil_a_unrounded);

    // 4. s, second stack = 347,000 / 1,200,000 = 347/1200.
    let s2 = r_full2.div(&r_phys2).expect("347/1200");
    assert_eq!(s2, q_ratio(347, 1200).expect("347/1200"));
    assert_golden(&card, "s_second_stack", s2.clone());

    // 5. Ceiling (a), second stack = 1 / (1 - 347/1200) = 1200/853.
    let ceil_a_s2 = one.sub(&s2).expect("853/1200").recip().expect("1200/853");
    assert_eq!(ceil_a_s2, q_ratio(1200, 853).expect("1200/853"));
    assert_golden(&card, "ceiling_a_second_stack", ceil_a_s2);

    // 6. Ceiling (b), illustrative C = 300 s, t in {60, 120}: (300+60)/60 = 6 and (300+120)/120 = 7/2.
    let ceil_b_lo = c_illus.add(&t_lo).expect("360").div(&t_lo).expect("6");
    let ceil_b_hi = c_illus.add(&t_hi).expect("420").div(&t_hi).expect("7/2");
    assert_eq!(ceil_b_lo, q_int(6));
    assert_eq!(ceil_b_hi, q_ratio(7, 2).expect("7/2"));
    assert_golden(&card, "ceiling_b_illustrative_t60", ceil_b_lo);
    assert_golden(&card, "ceiling_b_illustrative_t120", ceil_b_hi);

    // 7. Ceiling (b), published C = 410 s, t in {60, 120}: 47/6 (7.8) and 53/12 (4.4). // stale-as-control: E7-2
    let ceil_b_pub_lo = c_pub.add(&t_lo).expect("470").div(&t_lo).expect("47/6");
    let ceil_b_pub_hi = c_pub.add(&t_hi).expect("530").div(&t_hi).expect("53/12");
    assert_eq!(ceil_b_pub_lo, q_ratio(47, 6).expect("47/6"));
    assert_eq!(ceil_b_pub_hi, q_ratio(53, 12).expect("53/12"));
    assert_golden(&card, "ceiling_b_published_t60", ceil_b_pub_lo);
    assert_golden(&card, "ceiling_b_published_t120", ceil_b_pub_hi);

    // 8. Ceiling (c) at f = 0, C = c_T = 410, c = 38: 410 / 38 = 205/19.
    let ceil_c_f0 = c_pub.div(&cheap_38).expect("205/19");
    assert_eq!(ceil_c_f0, q_ratio(205, 19).expect("205/19"));
    assert_golden(&card, "ceiling_c_at_f0", ceil_c_f0);

    // 9. Largest c that reaches ten at any f: C / 10 = 41 GPU-s.
    let max_c = c_pub.div(&ten).expect("41");
    assert_eq!(max_c, q_int(41));
    assert_golden(&card, "largest_c_for_ten", max_c.clone());

    // 10. f for ten at c = 38: (41 - 38) / 410 = 3/410.
    let f_ten_38 = max_c.sub(&cheap_38).expect("3").div(&c_pub).expect("3/410");
    assert_eq!(f_ten_38, q_ratio(3, 410).expect("3/410"));
    assert_golden(&card, "f_for_ten_at_c38", f_ten_38);

    // 11. f for ten at c = 10: (41 - 10) / 410 = 31/410.
    let f_ten_10 = max_c
        .sub(&cheap_10)
        .expect("31")
        .div(&c_pub)
        .expect("31/410");
    assert_eq!(f_ten_10, q_ratio(31, 410).expect("31/410"));
    assert_golden(&card, "f_for_ten_at_c10", f_ten_10);
}

#[test]
fn gb_09_mechanism() {
    let card = load_gb09();
    let s1_rounded = input_rat(&card, "s_first_stack_rounded");
    let s1_exact = input_rat(&card, "stack1_train_rate")
        .div(&input_rat(&card, "stack1_step_rate"))
        .expect("41/47");
    let s2_exact = input_rat(&card, "stack2_full_step_rate")
        .div(&input_rat(&card, "stack2_physics_rate"))
        .expect("347/1200");
    let c_pub = input_rat(&card, "published_train_time");
    let c_illus = input_rat(&card, "illustrative_cycle_c");
    let t_lo = input_rat(&card, "agent_latency_lo");
    let t_hi = input_rat(&card, "agent_latency_hi");
    let cheap_38 = input_rat(&card, "cheap_rung_c");
    let cheap_10 = input_rat(&card, "cheap_rung_c_alt");
    let ten = input_rat(&card, "target_ratio");

    // Direct calculator lane checks.
    assert_golden(
        &card,
        "ceiling_a_from_rounded_share",
        step_share_ceiling(&s1_rounded).expect("step_share_ceiling(0.87)"),
    );
    assert_golden(
        &card,
        "ceiling_a_from_unrounded_share",
        step_share_ceiling(&s1_exact).expect("step_share_ceiling(41/47)"),
    );
    assert_golden(
        &card,
        "ceiling_a_second_stack",
        step_share_ceiling(&s2_exact).expect("step_share_ceiling(347/1200)"),
    );
    assert_golden(
        &card,
        "ceiling_b_illustrative_t60",
        turn_cap(&c_illus, &t_lo).expect("turn_cap(300, 60)"),
    );
    assert_golden(
        &card,
        "ceiling_b_illustrative_t120",
        turn_cap(&c_illus, &t_hi).expect("turn_cap(300, 120)"),
    );
    assert_golden(
        &card,
        "ceiling_b_published_t60",
        turn_cap(&c_pub, &t_lo).expect("turn_cap(410, 60)"),
    );
    assert_golden(
        &card,
        "ceiling_b_published_t120",
        turn_cap(&c_pub, &t_hi).expect("turn_cap(410, 120)"),
    );
    assert_golden(
        &card,
        "ceiling_c_at_f0",
        compute_per_decision(&c_pub, &cheap_38, &c_pub, &Rational::zero())
            .expect("compute_per_decision f=0"),
    );
    assert_golden(
        &card,
        "f_for_ten_at_c38",
        max_trained_fraction(&c_pub, &cheap_38, &c_pub, &ten)
            .expect("max_f c=38")
            .expect("Some(3/410)"),
    );
    assert_golden(
        &card,
        "f_for_ten_at_c10",
        max_trained_fraction(&c_pub, &cheap_10, &c_pub, &ten)
            .expect("max_f c=10")
            .expect("Some(31/410)"),
    );

    // Phase-ledger lane: synthetic ledger whose shares are 82/94 (step) and 12/94 (non-step).
    let ledger_json = r#"{
        "schema": "frob.thesis.phase-ledger/1",
        "fixture_kind": "synthetic",
        "label": "measured",
        "wall_clock_us": 94000000,
        "phases": [
            { "name": "env_step", "duration_us": 82000000, "role": "step" },
            { "name": "inference_and_update", "duration_us": 12000000, "role": "untouched" }
        ],
        "unfinished_share": { "num": 12, "den": 100 },
        "incumbent_cycle_s": 410,
        "our_cycle_s": 120,
        "training_s": 410,
        "agent_latency_s": 60,
        "c_inc_gpu_s": 410,
        "cheap_gpu_s": 38,
        "c_train_gpu_s": 410,
        "trained_fraction": { "num": 0, "den": 1 },
        "general_f": { "num": 82, "den": 94 },
        "general_r": "infinite",
        "general_h": { "num": 0, "den": 1 },
        "pruning_p": { "num": 75, "den": 100 },
        "paired_rho": { "num": 9, "den": 10 }
    }"#;

    let ledger = PhaseLedger::parse_bytes(ledger_json.as_bytes())
        .expect("synthetic 82/94 + 12/94 ledger must parse");
    let report = ceilings(&ledger).expect("ceilings report must evaluate");
    assert_eq!(report.phase_sum_us, 94_000_000);
    assert_eq!(report.wall_clock_us, 94_000_000);

    let find_entry = |calc_name: &str| {
        report
            .ceilings
            .iter()
            .find(|c| c.calculator == calc_name)
            .unwrap_or_else(|| panic!("missing ceiling entry `{calc_name}`"))
    };

    let step_entry = find_entry("step_share_ceiling");
    assert_eq!(step_entry.binding_quantity, "step share");
    assert_golden(
        &card,
        "ceiling_a_from_unrounded_share",
        step_entry.rational.clone(),
    );

    let turn_entry = find_entry("turn_cap");
    assert_eq!(turn_entry.binding_quantity, "agent latency");
    assert_golden(
        &card,
        "ceiling_b_published_t60",
        turn_entry.rational.clone(),
    );

    let comp_entry = find_entry("compute_per_decision");
    assert_eq!(comp_entry.binding_quantity, "cheap rung");
    assert_golden(&card, "ceiling_c_at_f0", comp_entry.rational.clone());

    assert_golden(
        &card,
        "f_for_ten_at_c38",
        report
            .max_trained_fraction
            .fraction
            .clone()
            .expect("Some(3/410)"),
    );

    // Second stack synthetic ledger: 347/1200 step share, 853/1200 untouched.
    let ledger2_json = r#"{
        "schema": "frob.thesis.phase-ledger/1",
        "fixture_kind": "synthetic",
        "label": "measured",
        "wall_clock_us": 1200000000,
        "phases": [
            { "name": "physics_step", "duration_us": 347000000, "role": "step" },
            { "name": "non_physics_env", "duration_us": 853000000, "role": "untouched" }
        ],
        "unfinished_share": { "num": 12, "den": 100 },
        "incumbent_cycle_s": 410,
        "our_cycle_s": 120,
        "training_s": 410,
        "agent_latency_s": 60,
        "c_inc_gpu_s": 410,
        "cheap_gpu_s": 38,
        "c_train_gpu_s": 410,
        "trained_fraction": { "num": 0, "den": 1 },
        "general_f": { "num": 347, "den": 1200 },
        "general_r": "infinite",
        "general_h": { "num": 0, "den": 1 },
        "pruning_p": { "num": 75, "den": 100 },
        "paired_rho": { "num": 9, "den": 10 }
    }"#;
    let ledger2 = PhaseLedger::parse_bytes(ledger2_json.as_bytes())
        .expect("synthetic 347/1200 ledger must parse");
    let rep2 = ceilings(&ledger2).expect("second-stack report");
    let step2 = rep2
        .ceilings
        .iter()
        .find(|c| c.calculator == "step_share_ceiling")
        .expect("step_share_ceiling");
    assert_eq!(step2.binding_quantity, "step share");
    assert_golden(&card, "ceiling_a_second_stack", step2.rational.clone());
}

#[test]
fn gb_09_no_f_reaches_ten_above_41() {
    let c_inc = q_int(410);
    let c_train = q_int(410);
    let ten = q_int(10);
    let c_above = q_ratio(41_001, 1_000).expect("41 + 1/1000");

    // Exact solver reports no non-negative f reaches 10 when c = 41 + 1/1000.
    let max_f =
        max_trained_fraction(&c_inc, &c_above, &c_train, &ten).expect("max_trained_fraction");
    assert_eq!(
        max_f, None,
        "c = 41.001 GPU-s > C/10 = 41 GPU-s must admit no f >= 0 reaching 10x"
    );

    // Explicitly verify every f >= 0 in [0, 1] yields ratio strictly below 10.
    for &(fn_num, fn_den) in &[
        (0i64, 1i64),
        (1, 100_000),
        (1, 10_000),
        (1, 1_000),
        (1, 100),
        (1, 10),
        (1, 2),
        (1, 1),
    ] {
        let f = q_ratio(fn_num, fn_den).expect("f");
        let r = compute_per_decision(&c_inc, &c_above, &c_train, &f).expect("ratio");
        assert!(
            r < ten,
            "at c = 41.001 and f = {fn_num}/{fn_den}, ratio {r} must be strictly below 10"
        );
    }

    // Boundary check at exact c = 41: f = 0 reaches 10 exactly, any f > 0 drops strictly below 10.
    let c_exact = q_int(41);
    assert_eq!(
        max_trained_fraction(&c_inc, &c_exact, &c_train, &ten).expect("max_f at 41"),
        Some(Rational::zero())
    );
    assert_eq!(
        compute_per_decision(&c_inc, &c_exact, &c_train, &Rational::zero()).expect("r at 41, f=0"),
        ten
    );
    assert!(
        compute_per_decision(
            &c_inc,
            &c_exact,
            &c_train,
            &q_ratio(1, 1_000_000).expect("tiny f")
        )
        .expect("r at 41, tiny f")
            < ten
    );
}

#[test]
fn gb_09_monotone() {
    let c_inc = q_int(410);
    let c_train = q_int(410);

    // Strictly decreasing in f for fixed c.
    let f_grid: Vec<Q> = [
        (0, 1),
        (1, 1000),
        (3, 410),
        (1, 50),
        (31, 410),
        (1, 4),
        (1, 2),
        (1, 1),
    ]
    .into_iter()
    .map(|(n, d)| q_ratio(n, d).expect("f"))
    .collect();

    for c_val in [10i64, 38, 41, 100] {
        let c = q_int(c_val);
        let ratios: Vec<Q> = f_grid
            .iter()
            .map(|f| compute_per_decision(&c_inc, &c, &c_train, f).expect("ratio"))
            .collect();
        for pair in ratios.windows(2) {
            assert!(
                pair[1] < pair[0],
                "ceiling (c) must strictly decrease as f increases at c = {c_val}: {} vs {}",
                pair[0],
                pair[1]
            );
        }
    }

    // Strictly decreasing in c for fixed f.
    let c_grid: Vec<Q> = [1i64, 5, 10, 25, 38, 41, 60, 100, 200]
        .into_iter()
        .map(q_int)
        .collect();
    for &(fn_num, fn_den) in &[(0i64, 1i64), (3, 410), (31, 410), (1, 2), (1, 1)] {
        let f = q_ratio(fn_num, fn_den).expect("f");
        let ratios: Vec<Q> = c_grid
            .iter()
            .map(|c| compute_per_decision(&c_inc, c, &c_train, &f).expect("ratio"))
            .collect();
        for pair in ratios.windows(2) {
            assert!(
                pair[1] < pair[0],
                "ceiling (c) must strictly decrease as c increases at f = {fn_num}/{fn_den}: {} vs {}",
                pair[0],
                pair[1]
            );
        }
    }
}

#[test]
fn gb_09_controls() {
    // Control (a): ceiling printed as 7.8 from rounded share 0.87 (1/(1 - 0.87) = 100/13 = 7.6923...) // stale-as-control: E7-2
    // fails the card print-consistency check (CardErrorKind::PrintedMismatch).
    let bad_printed_card = r#"schema = "frob.card/1"
id = "synthetic"
title = "Control (a): 7.8 printed from rounded share 0.87" # stale-as-control: E7-2
owner_crate = "frob-conformance"
first_milestone = "M0"
arithmetic = "exact"
supports = ["§2.3", "§36.4"]
intuition = "1/(1 - 0.87) rounds to 7.7, not 7.8." # stale-as-control: E7-2
assumptions = ["Rounded share s = 0.87."]
flip = ["Unrounded share 82/94 gives 47/6 = 7.833..."] # stale-as-control: E7-2

[[input]]
name = "s"
value = "87/100"
unit = "1"
tag = "illustrative"

[[output]]
name = "ceiling_a_from_rounded_share"
value = "100/13"
unit = "1"
printed = "7.8" # stale-as-control: E7-2
tol_kind = "exact"

[[control]]
name = "e7-2"
defect = "print 7.8 from 1/(1 - 0.87)" # stale-as-control: E7-2
expect = "PrintedMismatch"
"#;
    let err_a = parse_card_bytes(bad_printed_card.as_bytes(), Some("synthetic"))
        .expect_err("100/13 printed as 7.8 must fail print-consistency check"); // stale-as-control: E7-2
    assert_eq!(
        err_a.kind,
        CardErrorKind::PrintedMismatch,
        "expected PrintedMismatch for 100/13 printed as 7.8, got {err_a}" // stale-as-control: E7-2
    );

    // Control (b): multiplying ceiling (a) (100/13 ≈ 7.7) and ceiling (c) (205/19 ≈ 10.8) -> ~83x
    // is rejected because both act on the same training denominator (step speedup measured on training
    // work that pruning already removed).
    let invalid_levers = [
        Lever {
            name: "cheap-rung pruning (ceiling c)".to_owned(),
            fraction_of_remaining: q_ratio(372, 410).expect("1 - 38/410"),
            speedup: Speedup::Infinite,
            removes_work: true,
            measured_on_removed_work: false,
        },
        Lever {
            name: "step speedup on unpruned training (ceiling a)".to_owned(),
            fraction_of_remaining: q_ratio(87, 100).expect("0.87"),
            speedup: Speedup::Infinite,
            removes_work: false,
            measured_on_removed_work: true,
        },
    ];
    let err_b = compose(&invalid_levers)
        .expect_err("multiplying ceilings (a) and (c) across shared denominator must be refused");
    assert_eq!(err_b.code, CODE_COMPOSE_REMOVED_WORK);

    // Control (c): a phase ledger with a missing phase (phases sum to 82,000,000 != wall_clock_us 94,000,000)
    // is refused by BOTH PhaseLedger::parse_bytes and ceilings().
    let missing_phase_json = r#"{
        "schema": "frob.thesis.phase-ledger/1",
        "fixture_kind": "synthetic",
        "label": "measured",
        "wall_clock_us": 94000000,
        "phases": [
            { "name": "env_step", "duration_us": 82000000, "role": "step" }
        ],
        "unfinished_share": { "num": 12, "den": 100 },
        "incumbent_cycle_s": 410,
        "our_cycle_s": 120,
        "training_s": 410,
        "agent_latency_s": 60,
        "c_inc_gpu_s": 410,
        "cheap_gpu_s": 38,
        "c_train_gpu_s": 410,
        "trained_fraction": { "num": 0, "den": 1 },
        "general_f": { "num": 82, "den": 94 },
        "general_r": "infinite",
        "general_h": { "num": 0, "den": 1 },
        "pruning_p": { "num": 75, "den": 100 },
        "paired_rho": { "num": 9, "den": 10 }
    }"#;
    let err_c = PhaseLedger::parse_bytes(missing_phase_json.as_bytes())
        .expect_err("ledger missing a phase must be refused at parse");
    assert_eq!(err_c.code(), CODE_PHASE_SUM_MISMATCH);
    assert!(matches!(
        err_c,
        ReportError::PhaseSumMismatch {
            wall_clock_us: 94_000_000,
            phase_sum_us: 82_000_000
        }
    ));

    // Also test direct ceilings() refusal on a mutated in-memory ledger with a dropped phase.
    let valid_json = missing_phase_json.replace(
        r#"{ "name": "env_step", "duration_us": 82000000, "role": "step" }"#,
        r#"{ "name": "env_step", "duration_us": 82000000, "role": "step" }, { "name": "other", "duration_us": 12000000, "role": "untouched" }"#,
    );
    let mut mutated_ledger = PhaseLedger::parse_bytes(valid_json.as_bytes()).expect("valid ledger");
    mutated_ledger.phases.pop();
    let err_c2 = ceilings(&mutated_ledger).expect_err("ceilings() must refuse missing phase");
    assert_eq!(err_c2.code(), CODE_PHASE_SUM_MISMATCH);
}
