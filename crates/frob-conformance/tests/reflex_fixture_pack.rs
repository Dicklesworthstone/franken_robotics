#![deny(unsafe_code)]

//! Independent exact-rational and host-arithmetic self-test for the Reflex
//! hand-fixture pack (`N22c-04`, §22.16, §22.20–§22.25, Appendix M.21).
//!
//! Covers every named test of the N22c-04 Test Plan:
//! - `pack_loads_and_validates`
//! - `pack_late_rows_allocated`
//! - `pack_speed_limit_rounding`
//! - `pack_hand_values`
//! - `pack_bar_beta_sweep`
//! - `pack_rimless_no_fixed_point_uphill`
//! - `pack_rimless_two_instances`
//! - `pack_every_fixture_has_mutant`
//!
//! Honors `FROB_N22C04_ROOT` so `scripts/e2e/reflex_fixture_pack.sh` can run
//! isolated scratch negative-control plants (e.g. 1-ULP last-digit mutation)
//! without touching committed files.

use std::collections::BTreeSet;
use std::env;
use std::fs;
use std::path::PathBuf;

use frob_cert::rational::Rational;
use frob_conformance::alloc::{
    ALLOCATIONS_PATH, AllocationLedger, RegistryKind, issue_pending, validate_ka_rows,
    validate_ledger,
};
use frob_conformance::gates_v0::GateRegistry;
use frob_conformance::known_answers::{ValidationOptions, load_and_validate, load_derivation_file};
use frob_conformance::reflex_fixtures::{
    LATE_FIXTURE_COUNT, LATE_SLUGS, PRIMARY_FIXTURE_COUNT, REFLEX_FIXTURES_DIR_REL,
    REFLEX_HANDFIXTURE_SCHEMA, RUN_FIXTURE_SCHEMA, ReflexFixturePack,
    bar_first_end_departure_ratio, parse_exact_rational, parse_handfixture_str,
    preslip_stop_distance, rimless_wheel_fixed_point, validate_pack_against_registries,
};
use frob_conformance::tiers::Tier;
use frob_core::testkit::registry::{Counterexamples, KNOWN_ANSWERS_PATH, KnownAnswers, Row};

fn active_root() -> PathBuf {
    if let Ok(raw) = env::var("FROB_N22C04_ROOT")
        && !raw.trim().is_empty()
    {
        return PathBuf::from(raw);
    }
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(|p| p.parent())
        .expect("workspace root")
        .to_path_buf()
}

fn q(s: &str) -> Rational {
    parse_exact_rational(s).expect("valid exact rational")
}

fn assert_printed_decimals(label: &str, computed: f64, expected_str: &str) {
    let decimals = expected_str
        .split_once('.')
        .map_or(0usize, |(_, frac)| frac.len());
    let formatted = format!("{computed:.decimals$}");
    assert_eq!(
        formatted, expected_str,
        "{label}: computed {computed:.12} rounded to {decimals} decimals is `{formatted}`, expected `{expected_str}`"
    );
}

#[test]
fn pack_loads_and_validates() {
    let root = active_root();
    let pack = ReflexFixturePack::load(&root).expect("load 16 + 8 Reflex hand fixtures");
    assert_eq!(pack.primary().count(), PRIMARY_FIXTURE_COUNT);
    assert_eq!(pack.late().count(), LATE_FIXTURE_COUNT);
    assert_eq!(
        pack.fixtures.len(),
        PRIMARY_FIXTURE_COUNT + LATE_FIXTURE_COUNT
    );

    // Every fixture carries `derived_by = "hand"` and lists tier G1 except Fixture 5 (G5).
    for fx in &pack.fixtures {
        assert_eq!(fx.schema, REFLEX_HANDFIXTURE_SCHEMA);
        assert_eq!(fx.derived_by, "hand");
        if fx.id == "reflex-05-zero-residual" {
            assert_eq!(fx.tier, Tier::G5Determinism);
        } else {
            assert_eq!(fx.tier, Tier::G1KnownAnswers);
        }
    }

    // Negative control 1: unknown field must be refused.
    let sample_path = root
        .join(REFLEX_FIXTURES_DIR_REL)
        .join("02_gauge_scoring.toml");
    let sample = fs::read_to_string(&sample_path).expect("read sample fixture");
    let with_unknown = format!("{sample}\nextra_unregistered_field = \"bad\"\n");
    let err_unknown = parse_handfixture_str(&with_unknown, "unknown_field.toml")
        .expect_err("unknown field must be refused");
    assert!(
        err_unknown.message.contains("extra_unregistered_field")
            || err_unknown.message.contains("unknown"),
        "expected unknown-field diagnostic, got: {err_unknown}"
    );

    // Negative control 2: N24b-03 run manifest schema `frob.fixture/1` must be refused by schema name.
    let run_manifest = sample.replace(REFLEX_HANDFIXTURE_SCHEMA, RUN_FIXTURE_SCHEMA);
    let err_schema = parse_handfixture_str(&run_manifest, "run_manifest.toml")
        .expect_err("frob.fixture/1 manifest must be refused");
    assert!(
        err_schema.message.contains(RUN_FIXTURE_SCHEMA)
            && err_schema.message.contains(REFLEX_HANDFIXTURE_SCHEMA),
        "schema refusal must name both schemas, got: {err_schema}"
    );

    // Negative control 3: `derived_by != "hand"` must be refused.
    let non_hand = sample.replace("derived_by = \"hand\"", "derived_by = \"candidate\"");
    let err_hand = parse_handfixture_str(&non_hand, "non_hand.toml")
        .expect_err("non-hand derivation must be refused");
    assert!(
        err_hand.message.contains("hand"),
        "expected hand-derivation refusal, got: {err_hand}"
    );

    // Negative control 4: binary float literal or raw integer in `[expected]` must be refused.
    let float_lit = sample.replace("score_m = \"1\"", "score_m = 1.0");
    let _ = parse_handfixture_str(&float_lit, "float_lit.toml")
        .expect_err("raw float literal in expected must be refused");
    let int_lit = sample.replace("score_m = \"1\"", "score_m = 1");
    let err_int = parse_handfixture_str(&int_lit, "int_lit.toml")
        .expect_err("raw integer literal in expected must be refused");
    assert!(
        err_int.message.contains("expected.score_m"),
        "expected field name in non-string refusal, got: {err_int}"
    );

    // All 8 late rows exist in known_answers.toml with valid derivations and pass N38a-12 loader.
    let opts = ValidationOptions::for_root(&root);
    let (ka, report) = load_and_validate(&root, &opts).expect("load known_answers.toml");
    for slug in LATE_SLUGS {
        let row = ka
            .all()
            .iter()
            .find(|r| r.slug == slug)
            .expect("late Reflex hand-case row present in known_answers.toml");
        assert!(
            !row.derivation.is_empty(),
            "{slug} must declare a derivation file"
        );
        let deriv = load_derivation_file(&root, &row.derivation)
            .expect("parse derivation file")
            .expect("derivation file exists");
        assert!(
            deriv.front_matter.serves_row(row),
            "{slug} derivation `{}` does not list row",
            row.derivation
        );
        let key = if row.id.is_empty() {
            row.slug.as_str()
        } else {
            row.id.as_str()
        };
        let rr = report.row(key).expect("row report");
        assert!(
            rr.flags.is_empty(),
            "{slug} carried unexpected flags: {:?}",
            rr.flags
        );
    }
}

#[test]
fn pack_late_rows_allocated() {
    let root = active_root();
    let ledger = AllocationLedger::load(&root).expect("load allocations.toml");
    let report = validate_ledger(&ledger, ALLOCATIONS_PATH).expect("validate allocations.toml");
    assert!(!report.ka_blocks.is_empty());

    let n22_blocks: Vec<_> = ledger
        .blocks
        .iter()
        .filter(|b| b.registry == RegistryKind::Ka && b.owner == "N22c-04")
        .collect();
    assert_eq!(
        n22_blocks.len(),
        1,
        "expected exactly one KA block for N22c-04 in allocations.toml"
    );
    let blk = n22_blocks[0];
    assert_eq!(blk.count, LATE_FIXTURE_COUNT as u64);
    assert_eq!(blk.tags, LATE_SLUGS);

    // Issue pending blocks on an in-memory copy to obtain the deterministic assigned block
    // range in committed file order, and verify all 8 late rows map contiguously in table order.
    let mut issued_ledger = ledger.clone();
    let _ = issue_pending(&mut issued_ledger, ALLOCATIONS_PATH).expect("issue_pending");
    validate_ledger(&issued_ledger, ALLOCATIONS_PATH).expect("validate issued ledger");

    let issued_blk = issued_ledger
        .blocks
        .iter()
        .find(|b| b.registry == RegistryKind::Ka && b.owner == "N22c-04")
        .expect("issued N22c-04 block");
    let first = issued_blk.first.expect("issued first");
    let last = issued_blk.last.expect("issued last");
    assert_eq!(last - first + 1, LATE_FIXTURE_COUNT as u64);

    let (ka, _) = KnownAnswers::load(&root).expect("load known_answers.toml");
    let mut mapped_rows: Vec<Row> = ka.all().to_vec();
    let mut seen_order = Vec::new();
    for (idx, slug) in LATE_SLUGS.iter().enumerate() {
        let expected_id = format!("KA-{}", first + idx as u64);
        let row = mapped_rows
            .iter_mut()
            .find(|r| r.slug == *slug)
            .expect("late row in known_answers.toml");
        if row.id.is_empty() {
            row.id = expected_id.clone();
        } else {
            assert_eq!(row.id, expected_id, "issued row {slug} out of table order");
        }
        seen_order.push(row.id.clone());
    }
    assert_eq!(seen_order.len(), LATE_FIXTURE_COUNT);

    // Planted negative control: numbering a late row outside the issued block MUST be refused
    // with `unallocated-number`.
    let outside_num = last + 500;
    let mut planted = mapped_rows.clone();
    let target = planted
        .iter_mut()
        .find(|r| r.slug == "reflex-lift-linear")
        .expect("reflex-lift-linear row");
    target.id = format!("KA-{outside_num}");

    let err = validate_ka_rows(&issued_ledger, &planted, KNOWN_ANSWERS_PATH, false, None)
        .expect_err("row numbered outside N22c-04 block must be refused");
    let msg = err.to_string();
    assert!(
        msg.contains("unallocated-number") && msg.contains(&format!("KA-{outside_num}")),
        "expected unallocated-number naming KA-{outside_num}, got: {msg}"
    );
}

#[test]
fn pack_speed_limit_rounding() {
    let root = active_root();
    let pack = ReflexFixturePack::load(&root).expect("load pack");
    let fx = pack
        .get("reflex-preslip-cart")
        .expect("reflex-preslip-cart fixture");

    let v0 = fx.input_rational("v0_m_s").expect("v0");
    let mu_low = fx.input_rational("mu_low").expect("mu_low");
    let g = fx.input_rational("g_m_s2").expect("g");
    let dt = fx.input_rational("dt_s").expect("dt");
    let trigger = fx.input_rational("trigger_m").expect("trigger");

    // 2 * mu_low * g = 2 * 0.3 * 9.81 = 5.886 = 2943/500 exact.
    let two_a_slip = Rational::from_i64(2)
        .mul(&mu_low)
        .expect("2*mu")
        .mul(&g)
        .expect("2*mu*g");
    assert_eq!(two_a_slip, q("5.886"));

    // Exact speed-limit rounding test:
    // v^2 / 5.886 + 0.02 * v <= 0.45 MUST hold at 1.5696 and FAIL at 1.5697.
    let v_admit = fx
        .expected_rational("speed_limit_m_s")
        .expect("speed_limit");
    assert_eq!(v_admit, q("1.5696"));
    let d_admit = preslip_stop_distance(&v_admit, &two_a_slip, &dt).expect("d_admit");
    assert!(
        d_admit <= trigger,
        "1.5696 m/s must satisfy stopping distance <= 0.45 m, got {}",
        d_admit.to_slash_string()
    );

    let v_over = q("1.5697");
    let d_over = preslip_stop_distance(&v_over, &two_a_slip, &dt).expect("d_over");
    assert!(
        d_over > trigger,
        "1.5697 m/s must exceed 0.45 m, got {}",
        d_over.to_slash_string()
    );

    // Printed discrete shield trigger 0.7196 m MUST be >= 4/5.886 + 0.04 (rounded UP).
    let exact_shield = preslip_stop_distance(&v0, &two_a_slip, &dt).expect("exact_shield");
    let printed_shield = fx
        .expected_rational("shield_threshold_m")
        .expect("shield_threshold_m");
    assert_eq!(printed_shield, q("0.7196"));
    assert!(
        printed_shield >= exact_shield,
        "printed shield threshold {} must be >= exact {}",
        printed_shield.to_slash_string(),
        exact_shield.to_slash_string()
    );
    // And 1 ULP lower (0.7195) would be unsafe (< exact_shield).
    assert!(
        q("0.7195") < exact_shield,
        "0.7195 m must lie strictly below exact discrete shield threshold"
    );
}

#[test]
fn pack_decimal_rational_parser() {
    // Terminating decimals reduce cleanly through BigInt::parse_strict + Rational::new.
    assert_eq!(q("0.5"), q("1/2"));
    assert_eq!(q("2.0"), q("2"));
    assert_eq!(q("0.040"), q("1/25"));
    assert_eq!(q("0.00005"), q("1/20000"));
    assert_eq!(q("-0.5"), q("-1/2"));
    assert_eq!(q("-2.0"), q("-2"));
    assert_eq!(q("-0.040"), q("-1/25"));
    assert_eq!(q("0"), Rational::zero());
    assert_eq!(q("0.0"), Rational::zero());
    assert_eq!(q("0.00"), Rational::zero());
    assert_eq!(q("-0.0"), Rational::zero());
    assert_eq!(q("25/3"), Rational::from_i64_pair(25, 3).expect("25/3"));
    assert_eq!(q("-1/2"), Rational::from_i64_pair(-1, 2).expect("-1/2"));

    // Strict slash pairs remain strict (unreduced fractions still refused).
    assert!(
        parse_exact_rational("5/10").is_err(),
        "unreduced slash fraction 5/10 must remain rejected"
    );
    assert!(
        parse_exact_rational("20/10").is_err(),
        "unreduced slash fraction 20/10 must remain rejected"
    );
    assert!(parse_exact_rational("").is_err());
    assert!(parse_exact_rational("1.").is_err());
    assert!(parse_exact_rational(".5").is_err());
}

#[test]
fn pack_hand_values() {
    let root = active_root();
    let pack = ReflexFixturePack::load(&root).expect("load pack");

    // Fixture 1: Filter observability (unobservable dim = 4; conventional drops to 3).
    let f1 = pack.get("reflex-01-filter-observability").expect("f1");
    assert_eq!(
        f1.expected_rational("unobservable_dim").expect("dim"),
        q("4")
    );
    assert_eq!(
        f1.expected_rational("spurious_conventional_dim")
            .expect("spurious"),
        q("3")
    );
    assert_eq!(
        f1.expected_field("value").expect("f1 value"),
        "unobservable_dim=4;directions=x,y,z,yaw"
    );

    // Fixture 2: Gauge scoring |2 - 1| = 1 m (verify both `score_m` and `expected.value`).
    let f2 = pack.get("reflex-02-gauge-scoring").expect("f2");
    let score = f2
        .input_rational("estimated_motion_m")
        .expect("est")
        .sub(&f2.input_rational("true_motion_m").expect("true"))
        .expect("sub")
        .abs();
    assert_eq!(score, f2.expected_rational("score_m").expect("score_m"));
    assert_eq!(score, f2.expected_rational("value").expect("f2 value"));
    assert_eq!(score, q("1"));
    assert_eq!(
        f2.expected_field("refusal_code").expect("f2 ref"),
        "FROB-REF-464"
    );

    // Fixture 3: Friction certificate y = (0.5, -1), y^T b = 25 - 30 = -5 N; nudged (0.49, -1) fails.
    let f3 = pack.get("reflex-03-friction-certificate").expect("f3");
    let fn_n = f3.input_rational("weight_n").expect("w");
    let ft_n = f3.input_rational("required_push_n").expect("push");
    let mu = f3.input_rational("mu").expect("mu");
    let dual_a = f3.input_rational("dual_a").expect("a");
    let dual_c = f3.input_rational("dual_c").expect("c");
    assert!(
        dual_a >= mu.mul(&dual_c.abs()).expect("mu*|c|"),
        "y = (0.5, -1) must lie in dual cone"
    );
    let ytb = dual_a
        .mul(&fn_n)
        .expect("a*fn")
        .add(&dual_c.mul(&ft_n).expect("c*ft"))
        .expect("ytb");
    assert_eq!(
        ytb,
        f3.expected_rational("dual_objective_n").expect("ytb_exp")
    );
    assert_eq!(ytb, q("-5"));
    assert_eq!(f3.expected_field("verdict").expect("v"), "infeasible");
    assert_eq!(f3.expected_field("class").expect("c"), "Certified");
    assert_eq!(
        f3.expected_field("value").expect("f3 value"),
        "infeasible;Certified;y=(1/2,-1);yTb=-5"
    );
    let nudged_a = f3.input_rational("nudged_dual_a").expect("nudged");
    assert!(
        nudged_a < mu.mul(&dual_c.abs()).expect("mu*|c|"),
        "nudged dual (0.49, -1) must lie strictly outside dual cone"
    );

    // Fixture 4: Two-link arm witness: tool=(0.4, 0.3), tau = (-3, -3) N*m; support = 25/3 N < 10 N.
    let f4 = pack.get("reflex-04-two-link-arm-witness").expect("f4");
    let l1 = f4.input_rational("l1_m").expect("l1");
    let l2 = f4.input_rational("l2_m").expect("l2");
    let tau_lim = f4.input_rational("tau_limit_nm").expect("tau_lim");
    let fx_req = f4.input_rational("required_fx_n").expect("fx");
    let fy_req = f4.input_rational("required_fy_n").expect("fy");
    // At q = (0, pi/2): tool = (l1, l2), J = [[-l2, -l2], [l1, 0]], tau = (-l2*Fx + l1*Fy, -l2*Fx).
    assert_eq!(l1, f4.expected_rational("tool_x_m").expect("tool_x"));
    assert_eq!(l2, f4.expected_rational("tool_y_m").expect("tool_y"));
    let tau1 = l2
        .negate()
        .mul(&fx_req)
        .expect("t1a")
        .add(&l1.mul(&fy_req).expect("t1b"))
        .expect("t1");
    let tau2 = l2.negate().mul(&fx_req).expect("t2");
    let support = tau_lim.div(&l2).expect("support");
    assert_eq!(tau1, f4.expected_rational("tau1_req_nm").expect("tau1"));
    assert_eq!(tau2, f4.expected_rational("tau2_req_nm").expect("tau2"));
    assert_eq!(
        support,
        f4.expected_rational("support_n").expect("support_n")
    );
    assert_eq!(support, q("25/3"));
    assert_eq!(f4.expected_rational("binding_joint").expect("bj"), q("2"));
    assert!(support < fx_req);

    // Fixture 5: Zero-residual bitwise-identity law (delta = 0 preserves exact digest; bias > 0 perturbs).
    let f5 = pack.get("reflex-05-zero-residual").expect("f5");
    let delta = f5.input_rational("residual_delta").expect("delta");
    let bias: f64 = f5
        .input("bias_mutant")
        .expect("bias")
        .parse()
        .expect("bias f64");
    assert_eq!(delta, Rational::zero());
    assert!(bias > 0.0 && (bias - 1e-6).abs() < 1e-18);
    let baseline = q("7/3");
    assert_eq!(baseline.add(&delta).expect("add 0"), baseline);
    assert_eq!(
        f5.expected_field("value").expect("f5 value"),
        "episode_digest==baseline_digest"
    );
    assert_eq!(
        f5.expected_field("exactness").expect("f5 exactness"),
        "exact-digest"
    );

    // Fixture 6: Sampling cost rows 65,536; 204,800; 40,500; episodes ceil(ln(0.05)/ln(0.99)) = 299.
    let f6 = pack.get("reflex-06-sampling-cost-rows").expect("f6");
    let prod_csv = |key: &str| -> i64 {
        f6.input(key)
            .expect("row input")
            .split(',')
            .map(|tok| tok.trim().parse::<i64>().expect("int"))
            .product()
    };
    assert_eq!(
        Rational::from_i64(prod_csv("row1")),
        f6.expected_rational("steps_row1").expect("r1")
    );
    assert_eq!(
        Rational::from_i64(prod_csv("row2")),
        f6.expected_rational("steps_row2").expect("r2")
    );
    assert_eq!(
        Rational::from_i64(prod_csv("row3")),
        f6.expected_rational("steps_row3").expect("r3")
    );
    assert_eq!(prod_csv("row1"), 65_536);
    assert_eq!(prod_csv("row2"), 204_800);
    assert_eq!(prod_csv("row3"), 40_500);
    let n_ep = (0.05_f64.ln() / 0.99_f64.ln()).ceil() as i64;
    assert_eq!(n_ep, 299);
    assert_eq!(
        Rational::from_i64(n_ep),
        f6.expected_rational("episodes_zero_fail").expect("ep")
    );
    assert!(0.99_f64.powi(298) > 0.05 && 0.99_f64.powi(299) <= 0.05);
    assert_eq!(
        f6.expected_field("refusal_code").expect("f6 ref"),
        "FROB-REF-817"
    );

    // Fixture 7: Rimless wheel multiplier = cos^2(pi/4) = 1/2 (fixed points also verified in pack_rimless_two_instances).
    let f7 = pack.get("reflex-07-rimless-wheel").expect("f7");
    assert_eq!(f7.expected_rational("multiplier").expect("mult"), q("1/2"));

    // Fixture 8: Transverse instability e^(-1) = 0.367879, e^(+1) = 2.718282.
    let f8 = pack.get("reflex-08-transverse-instability").expect("f8");
    assert_printed_decimals(
        "f8 fix_multiplier",
        (-1.0_f64).exp(),
        f8.expected_field("fix_multiplier").expect("fix"),
    );
    assert_printed_decimals(
        "f8 antisymmetric_multiplier",
        1.0_f64.exp(),
        f8.expected_field("antisymmetric_multiplier").expect("anti"),
    );

    // Fixture 9: Bar on two supports (beta = 1/3 -> coupled 1/2, seq depart 1/4, KE 1/16, offdiag 2/3).
    let f9 = pack.get("reflex-09-bar-two-supports").expect("f9");
    let beta = f9.input_rational("beta").expect("beta");
    let one = Rational::one();
    let two = Rational::from_i64(2);
    let one_plus_beta = one.add(&beta).expect("1+b");
    let first_imp = one.div(&one_plus_beta).expect("1/(1+b)");
    let other_app = two
        .mul(&beta)
        .expect("2b")
        .div(&one_plus_beta)
        .expect("2b/(1+b)");
    let depart = bar_first_end_departure_ratio(&beta).expect("depart");
    // Kinetic energy after second plastic impact on a rigid bar with beta = 1/3:
    // v_end1 = v/4, v_end2 = 0 => v_cm = v/8, a*omega = v/8;
    // KE = 1/2 m (v_cm^2 + k^2 omega^2) = 1/2 m v^2 * (1/64 + (1/beta)/64) = 1/2 m v^2 * (1 + 3)/64 = (1/16) * (1/2 m v^2).
    let v_cm_ratio = depart.div(&two).expect("v_cm");
    let ke_frac = v_cm_ratio
        .pow_u32(2)
        .expect("v_cm^2")
        .mul(&one.add(&one.div(&beta).expect("1/b")).expect("1+1/b"))
        .expect("ke");
    let delassus = one.sub(&beta).expect("1-b");
    let coupled_imp = one.div(&two).expect("1/2");
    assert_eq!(
        coupled_imp,
        f9.expected_rational("coupled_impulse_over_mv")
            .expect("coupled")
    );
    assert_eq!(
        first_imp,
        f9.expected_rational("seq_first_impulse_over_mv")
            .expect("p1")
    );
    assert_eq!(
        other_app,
        f9.expected_rational("seq_other_approach_over_v")
            .expect("v2")
    );
    assert_eq!(
        depart,
        f9.expected_rational("seq_first_depart_over_v").expect("v1")
    );
    assert_eq!(
        ke_frac,
        f9.expected_rational("seq_ke_fraction").expect("ke_exp")
    );
    assert_eq!(
        delassus,
        f9.expected_rational("delassus_offdiag_times_m")
            .expect("del")
    );
    assert_eq!(depart, q("1/4"));
    assert_eq!(ke_frac, q("1/16"));

    // Fixture 10: Energy drop-stop card (0.64, 0.50, 0.25 -> 1.49 J, 50.5 ms, 45.5 ms, 50 kg).
    let f10 = pack.get("reflex-10-energy-drop-stop").expect("f10");
    let m_cart = f10.input_rational("cart_mass_kg").expect("m");
    let v_cart = f10.input_rational("speed_m_s").expect("v");
    let p_drv = f10.input_rational("drive_power_w").expect("P");
    let t_cut = f10.input_rational("cutoff_delay_s").expect("t");
    let slope = f10.input_rational("slope_grade").expect("slope");
    let stroke = f10.input_rational("stroke_m").expect("stroke");
    let g_val = f10.input_rational("g_m_s2").expect("g");
    let spr = f10.input_rational("spring_j").expect("spr");
    let f_abs = f10.input_rational("absorber_force_n").expect("fabs");
    let extra_res = f10.input_rational("extra_reserve_j").expect("res");
    let t_ub = q("1/2")
        .mul(&m_cart)
        .expect("0.5m")
        .mul(&v_cart.pow_u32(2).expect("v^2"))
        .expect("t_ub");
    let w_drv = p_drv.mul(&t_cut).expect("w_drv");
    let w_grav_exact = m_cart
        .mul(&g_val)
        .expect("mg")
        .mul(&stroke)
        .expect("mgs")
        .mul(&slope)
        .expect("grav");
    assert_eq!(t_ub, f10.expected_rational("t_ub_j").expect("t_ub_exp"));
    assert_eq!(
        w_drv,
        f10.expected_rational("w_drive_j").expect("w_drv_exp")
    );
    assert_eq!(w_grav_exact, q("3924/15625"));
    assert_eq!(w_grav_exact, q("0.251136"));
    assert_printed_decimals(
        "f10 w_grav_j",
        0.251_136,
        f10.expected_field("w_grav_j").expect("w_grav_exp"),
    );
    let w_grav_printed = f10.expected_rational("w_grav_j").expect("wg_p");
    let total_j = t_ub
        .add(&w_drv)
        .expect("a")
        .add(&w_grav_printed)
        .expect("b")
        .add(&spr)
        .expect("total");
    let w_abs = f_abs.mul(&stroke).expect("w_abs");
    assert_eq!(
        total_j,
        f10.expected_rational("w_total_j").expect("tot_exp")
    );
    assert_eq!(w_abs, f10.expected_rational("w_abs_j").expect("abs_exp"));
    assert!(total_j <= w_abs);
    let non_drive = t_ub.add(&w_grav_printed).expect("a").add(&spr).expect("b");
    assert_eq!(non_drive, q("0.99"));
    let t_max_ms = w_abs
        .sub(&non_drive)
        .expect("rem")
        .div(&p_drv)
        .expect("s")
        .mul(&q("1000"))
        .expect("ms");
    let t_res_ms = w_abs
        .sub(&non_drive.add(&extra_res).expect("r"))
        .expect("rem2")
        .div(&p_drv)
        .expect("s2")
        .mul(&q("1000"))
        .expect("ms2");
    assert_eq!(
        t_max_ms,
        f10.expected_rational("longest_cutoff_ms").expect("tmax")
    );
    assert_eq!(
        t_res_ms,
        f10.expected_rational("longest_cutoff_reserved_ms")
            .expect("tres")
    );
    assert_eq!(t_max_ms, q("50.5"));
    assert_eq!(t_res_ms, q("45.5"));
    let j_rot = f10.input_rational("rotor_inertia_kg_m2").expect("jr");
    let gear = f10.input_rational("gear_ratio").expect("N");
    let rad = f10.input_rational("wheel_radius_m").expect("r");
    let m_rot = gear
        .pow_u32(2)
        .expect("N^2")
        .mul(&j_rot)
        .expect("N^2 J")
        .div(&rad.pow_u32(2).expect("r^2"))
        .expect("m_rot");
    assert_eq!(
        m_rot,
        f10.expected_rational("rotor_eff_mass_kg")
            .expect("m_rot_exp")
    );
    assert_eq!(m_rot, q("50"));
    assert_eq!(
        f10.expected_field("refusal_code").expect("f10 ref"),
        "FROB-REF-451"
    );

    // Fixture 11: Shield projection lambda = 1/2, u = (1, 1/2); unboxed (5/4, 1/4); clipped (1, 1/4) violates.
    let f11 = pack.get("reflex-11-shield-projection").expect("f11");
    let lam = f11.expected_rational("lambda").expect("lam");
    let u1 = f11.expected_rational("u1").expect("u1");
    let u2 = f11.expected_rational("u2").expect("u2");
    let rhs = f11.input_rational("row_rhs").expect("rhs");
    assert_eq!(lam, q("1/2"));
    assert_eq!(u1, q("1"));
    assert_eq!(u2, q("1/2"));
    assert_eq!(u1.add(&u2).expect("sum"), rhs);
    let unb_u1 = f11
        .input_rational("u_pi_1")
        .expect("p1")
        .add(&q("1/4"))
        .expect("u1");
    let unb_u2 = f11
        .input_rational("u_pi_2")
        .expect("p2")
        .add(&q("1/4"))
        .expect("u2");
    assert_eq!(unb_u1, f11.expected_rational("unboxed_u1").expect("uu1"));
    assert_eq!(unb_u2, f11.expected_rational("unboxed_u2").expect("uu2"));
    assert!(
        f11.expected_rational("clipped_u1")
            .expect("c1")
            .add(&f11.expected_rational("clipped_u2").expect("c2"))
            .expect("csum")
            < rhs
    );

    // Fixture 12: Damping injection backup (safe margin +1 -> -0.5 J; mutant margin -1 -> v1=-2, +1.5 J).
    let f12 = pack.get("reflex-12-damping-injection-backup").expect("f12");
    let m12 = f12.input_rational("mass_kg").expect("m");
    let h12 = f12.input_rational("h_s").expect("h");
    let kd_safe = f12.input_rational("safe_kd_n_s_m").expect("kd_safe");
    let safe_margin = two
        .mul(&m12)
        .expect("2m")
        .sub(&h12.mul(&kd_safe).expect("hk_safe"))
        .expect("sm");
    let kappa_safe = h12.mul(&kd_safe).expect("hk_safe").div(&m12).expect("ks");
    let v1_safe = one.sub(&kappa_safe).expect("v1s");
    let de_safe = q("1/2")
        .mul(&m12)
        .expect("0.5m")
        .mul(&v1_safe.pow_u32(2).expect("v1s^2").sub(&one).expect("dvs2"))
        .expect("des");
    assert_eq!(
        safe_margin,
        f12.expected_rational("safe_margin").expect("sm_exp")
    );
    assert_eq!(
        de_safe,
        f12.expected_rational("safe_delta_e_j").expect("des_exp")
    );
    assert_eq!(de_safe, q("-1/2"));
    let kd_mut = f12.input_rational("mutant_kd_n_s_m").expect("kd");
    let margin = two
        .mul(&m12)
        .expect("2m")
        .sub(&h12.mul(&kd_mut).expect("hk"))
        .expect("m");
    let kappa_mut = h12.mul(&kd_mut).expect("hk").div(&m12).expect("k");
    let v1_mut = one.sub(&kappa_mut).expect("v1");
    let de_mut = q("1/2")
        .mul(&m12)
        .expect("0.5m")
        .mul(&v1_mut.pow_u32(2).expect("v1^2").sub(&one).expect("dv2"))
        .expect("de");
    assert_eq!(margin, f12.expected_rational("mutant_margin").expect("mm"));
    assert_eq!(v1_mut, f12.expected_rational("mutant_v1_m_s").expect("v1e"));
    assert_eq!(
        de_mut,
        f12.expected_rational("mutant_delta_e_j").expect("dee")
    );
    assert_eq!(de_mut, q("3/2"));

    // Fixture 13: Two latches under C2 mirror swap: deterministic mirror-tied policies fail (0),
    // while the uniform equivariant-in-law distribution over {(1,0), (0,1)} succeeds with prob 1.
    let f13 = pack.get("reflex-13-two-latches").expect("f13");
    let latches: u8 = f13.input("latches").expect("latches").parse().expect("u8");
    let req_closed: u8 = f13
        .input("required_closed")
        .expect("req_closed")
        .parse()
        .expect("u8");
    assert_eq!(latches, 2);
    assert_eq!(req_closed, 1);
    let all_actions = [(0u8, 0u8), (0, 1), (1, 0), (1, 1)];
    let det_equivariant: Vec<(u8, u8)> = all_actions
        .iter()
        .copied()
        .filter(|(l, r)| l == r)
        .collect();
    let det_successes = det_equivariant
        .iter()
        .filter(|(l, r)| l + r == req_closed)
        .count() as i64;
    let in_law_support: Vec<(u8, u8)> = all_actions
        .iter()
        .copied()
        .filter(|(l, r)| l + r == req_closed)
        .collect();
    assert_eq!(in_law_support.len(), 2);
    // Swapping (l, r) -> (r, l) maps the support onto itself, so uniform distribution is C2-invariant.
    for &(l, r) in &in_law_support {
        assert!(in_law_support.contains(&(r, l)));
    }
    let in_law_prob =
        Rational::from_i64_pair(in_law_support.len() as i64, in_law_support.len() as i64)
            .expect("prob 1");
    let det_prob = Rational::from_i64(det_successes);
    assert_eq!(
        in_law_prob,
        f13.expected_rational("in_law_success").expect("in_law")
    );
    assert_eq!(
        det_prob,
        f13.expected_rational("tied_deterministic_success")
            .expect("tied")
    );
    assert_eq!(
        f13.expected_field("value").expect("f13 value"),
        "in_law_success=1;tied_deterministic_success=0"
    );

    // Fixture 14: Planted asymmetries (C2 x C2 order 4 -> subgroups of order 2).
    let f14 = pack.get("reflex-14-planted-asymmetries").expect("f14");
    assert_eq!(f14.expected_rational("mech_order").expect("mo"), q("4"));
    for k in [
        "usable_after_side_slope_order",
        "usable_after_front_lidar_order",
        "usable_after_off_centre_order",
        "usable_after_patch_order",
    ] {
        assert_eq!(f14.expected_rational(k).expect("order"), q("2"));
    }

    // Fixture 15: Skill refinement {stable, fall} \ {stable} = {fall}.
    let f15 = pack.get("reflex-15-skill-refinement").expect("f15");
    let conc: BTreeSet<&str> = f15
        .input("concrete_successors")
        .expect("c")
        .split(',')
        .collect();
    let abst: BTreeSet<&str> = f15
        .input("abstract_successors")
        .expect("a")
        .split(',')
        .collect();
    let uncovered: Vec<&str> = conc.difference(&abst).copied().collect();
    assert_eq!(uncovered, vec![f15.expected_field("uncovered").expect("u")]);

    // Fixture 16: Floating base support = 0.4 * 10 * 9.81 = 39.24 N = 981/25 N < 50 N.
    let f16 = pack.get("reflex-16-floating-base-allocation").expect("f16");
    let f_floor = f16
        .input_rational("mu_min")
        .expect("mu")
        .mul(&f16.input_rational("base_mass_kg").expect("m"))
        .expect("mu*m")
        .mul(&f16.input_rational("g_m_s2").expect("g"))
        .expect("support");
    assert_eq!(f_floor, f16.expected_rational("support_n").expect("sn"));
    assert_eq!(
        f_floor,
        f16.expected_rational("support_decimal_n").expect("sdn"),
        "fixture 16 support_decimal_n mismatch: computed {f_floor} vs expected {}",
        f16.expected_field("support_decimal_n")
            .unwrap_or("<missing>")
    );
    assert_eq!(f_floor, q("39.24"));
    assert!(f_floor < f16.input_rational("required_push_n").expect("req"));
    assert!(
        f16.input_rational("required_push_n").expect("req")
            <= f16.input_rational("arm_max_force_n").expect("arm")
    );

    // Late 1: reflex-lift-linear diag(1, 0.9).
    let l1 = pack.get("reflex-lift-linear").expect("l1");
    assert_eq!(l1.expected_rational("a_11").expect("a11"), q("1"));
    assert_eq!(l1.expected_rational("a_12").expect("a12"), q("0"));
    assert_eq!(l1.expected_rational("a_21").expect("a21"), q("0"));
    assert_eq!(
        l1.input_rational("a").expect("a"),
        l1.expected_rational("eigenvalue").expect("ev")
    );
    assert_eq!(l1.expected_rational("a_22").expect("a22"), q("9/10"));

    // Late 2: reflex-lift-abs fit x^2 -> 0 training residual on {-1,0,1}, 0.25 vs 0.5 at x=0.5.
    let l2 = pack.get("reflex-lift-abs").expect("l2");
    for pt in [q("-1"), q("0"), q("1")] {
        let pred = pt.pow_u32(2).expect("sq");
        assert_eq!(pred, pt.abs(), "x^2 matches |x| on training point");
    }
    assert_eq!(
        l2.expected_rational("train_residual").expect("tr"),
        Rational::zero()
    );
    let xh = l2.input_rational("held_out_x").expect("xh");
    assert_eq!(
        xh.pow_u32(2).expect("pred"),
        l2.expected_rational("predicted_at_half").expect("p")
    );
    assert_eq!(xh.abs(), l2.expected_rational("true_at_half").expect("t"));
    assert_ne!(xh.pow_u32(2).expect("p"), xh.abs());
    assert_eq!(l2.expected_field("verdict").expect("l2v"), "denied");

    // Late 3: reflex-preslip-cart stopping distances, crossing speed, overshoots.
    let l3 = pack.get("reflex-preslip-cart").expect("l3");
    let d_high = q("2").pow_u32(2).expect("v^2").div(&q("10")).expect("d1");
    assert_eq!(d_high, l3.expected_rational("d_high_m").expect("d1e"));
    let d_low_f = 4.0_f64 / 5.886_f64;
    assert_printed_decimals(
        "l3 d_low_m",
        d_low_f,
        l3.expected_field("d_low_m").expect("d2"),
    );
    let v_cross = (4.0_f64 - 5.886_f64 * 0.45_f64).sqrt();
    assert_printed_decimals(
        "l3 crossing_speed",
        v_cross,
        l3.expected_field("crossing_speed_m_s").expect("vc"),
    );
    assert_printed_decimals(
        "l3 overshoot",
        d_low_f - 0.45_f64,
        l3.expected_field("overshoot_m").expect("ov"),
    );
    assert_printed_decimals(
        "l3 mutant_overshoot",
        d_low_f - (0.70_f64 - 2.0_f64 * 0.02_f64),
        l3.expected_field("mutant_overshoot_m").expect("mov"),
    );

    // Late 4: reflex-lane-cart braking distances 1.019, 0.255, 0.408, overrun 0.612, 3072 steps.
    let l4 = pack.get("reflex-lane-cart").expect("l4");
    let d_02 = 4.0_f64 / (2.0 * 0.2 * 9.81);
    let d_08 = 4.0_f64 / (2.0 * 0.8 * 9.81);
    let d_05 = 4.0_f64 / (2.0 * 0.5 * 9.81);
    assert_printed_decimals("l4 d_low", d_02, l4.expected_field("d_low_m").expect("dl"));
    assert_printed_decimals(
        "l4 d_high",
        d_08,
        l4.expected_field("d_high_m").expect("dh"),
    );
    assert_printed_decimals("l4 d_nom", d_05, l4.expected_field("d_nom_m").expect("dn"));
    assert_printed_decimals(
        "l4 overrun",
        d_02 - d_05,
        l4.expected_field("overrun_m").expect("ov"),
    );
    assert_eq!(
        Rational::from_i64(64 * 16 * 3),
        l4.expected_rational("steps_per_tick").expect("s")
    );
    assert_eq!(
        l4.expected_rational("breakeven_low_gpu_s").expect("bl"),
        q("2.0")
    );
    assert_eq!(
        l4.expected_rational("breakeven_high_gpu_s").expect("bh"),
        q("12.0")
    );

    // Late 5: reflex-planar-loop exp(-2*pi).
    let l5 = pack.get("reflex-planar-loop").expect("l5");
    assert_eq!(
        l5.expected_rational("trivial_multiplier").expect("tm"),
        q("1")
    );
    let sec_mu1 = (-2.0_f64 * std::f64::consts::PI).exp();
    let exp_mu1 = l5.expected_f64("section_multiplier_mu1").expect("sec");
    assert!(
        (sec_mu1 - exp_mu1).abs() / exp_mu1 < 1e-12,
        "planar loop section multiplier mismatch: {sec_mu1} vs {exp_mu1}"
    );
    assert_eq!(l5.expected_rational("dr_dmu").expect("dr"), q("1"));
    assert_eq!(l5.expected_rational("dt_dmu").expect("dt"), q("0"));

    // Late 6: reflex-rimless-autonomous cos^2(pi/4) = 1/2.
    let l6 = pack.get("reflex-rimless-autonomous").expect("l6");
    assert_eq!(
        l6.expected_rational("trivial_multiplier").expect("t"),
        q("1")
    );
    assert_eq!(
        l6.expected_rational("section_multiplier").expect("s"),
        q("1/2")
    );

    // Late 7: reflex-two-modes BA = [[1/4, 1/2], [1/2, 5/4]], eig = 3/4 + 1/sqrt(2) = 1.457107,
    // per-stride bound = (1 + sqrt(2))/2 = 1.207107.
    let l7 = pack.get("reflex-two-modes").expect("l7");
    let a11 = l7.input_rational("a11").expect("a11");
    let a12 = l7.input_rational("a12").expect("a12");
    let a21 = l7.input_rational("a21").expect("a21");
    let a22 = l7.input_rational("a22").expect("a22");
    // B = A^T => BA = A^T * A.
    let ba11 = a11
        .mul(&a11)
        .expect("m")
        .add(&a21.mul(&a21).expect("m"))
        .expect("a");
    let ba12 = a11
        .mul(&a12)
        .expect("m")
        .add(&a21.mul(&a22).expect("m"))
        .expect("a");
    let ba21 = a12
        .mul(&a11)
        .expect("m")
        .add(&a22.mul(&a21).expect("m"))
        .expect("a");
    let ba22 = a12
        .mul(&a12)
        .expect("m")
        .add(&a22.mul(&a22).expect("m"))
        .expect("a");
    assert_eq!(ba11, l7.expected_rational("ba11").expect("ba11"));
    assert_eq!(ba12, l7.expected_rational("ba12").expect("ba12"));
    assert_eq!(ba21, l7.expected_rational("ba21").expect("ba21"));
    assert_eq!(ba22, l7.expected_rational("ba22").expect("ba22"));
    let max_eig = 0.75_f64 + 1.0_f64 / 2.0_f64.sqrt();
    let per_stride = (1.0_f64 + 2.0_f64.sqrt()) / 2.0_f64;
    assert!((per_stride * per_stride - max_eig).abs() < 1e-15);
    assert_printed_decimals(
        "l7 max_eig",
        max_eig,
        l7.expected_field("max_eig").expect("me"),
    );
    assert_printed_decimals(
        "l7 per_stride",
        per_stride,
        l7.expected_field("per_stride_bound").expect("ps"),
    );
    assert_eq!(
        l7.expected_field("verdict").expect("l7v"),
        "unstable-sequence"
    );
    assert_eq!(l7.expected_field("word").expect("l7w"), "A,B");

    // Late 8: reflex-sampled-damper k=3 (-2, +1.5, naive -3), k=2 (-1, 0), k=1 (0, -0.5),
    // delayed k=3/2 -> rho^2 = 3/2, rho = 1.224745.
    let l8 = pack.get("reflex-sampled-damper").expect("l8");
    for (k_str, v_key, de_key) in [
        ("3", "k3_v1", "k3_delta_e"),
        ("2", "k2_v1", "k2_delta_e"),
        ("1", "k1_v1", "k1_delta_e"),
    ] {
        let k = q(k_str);
        let v1 = one.sub(&k).expect("1-k");
        let de = q("1/2")
            .mul(&v1.pow_u32(2).expect("v1^2").sub(&one).expect("dv2"))
            .expect("de");
        assert_eq!(v1, l8.expected_rational(v_key).expect("v_exp"));
        assert_eq!(de, l8.expected_rational(de_key).expect("de_exp"));
    }
    assert_eq!(l8.expected_rational("k3_naive_work").expect("nw"), q("-3"));
    let k_del = l8.input_rational("delayed_kappa").expect("kd");
    assert_eq!(k_del, l8.expected_rational("delayed_rho_sq").expect("rsq"));
    assert_printed_decimals(
        "l8 delayed_rho",
        1.5_f64.sqrt(),
        l8.expected_field("delayed_rho").expect("dr"),
    );
}

#[test]
fn pack_bar_beta_sweep() {
    let root = active_root();
    let pack = ReflexFixturePack::load(&root).expect("load pack");
    let f9 = pack.get("reflex-09-bar-two-supports").expect("f9");
    let raw_betas: Vec<&str> = f9
        .input("beta_sweep")
        .expect("beta_sweep")
        .split(',')
        .map(str::trim)
        .collect();
    assert_eq!(raw_betas, vec!["1/3", "1/2", "1", "2"]);

    let expected_ratios = [q("1/4"), q("2/9"), q("0"), q("-4/9")];
    for (beta_s, want) in raw_betas.iter().zip(expected_ratios.iter()) {
        let beta = q(beta_s);
        let got = bar_first_end_departure_ratio(&beta).expect("departure ratio");
        assert_eq!(got, *want, "beta={beta_s}: mismatch");
        assert_eq!(
            got.is_positive(),
            beta < Rational::one(),
            "beta={beta_s}: departure speed must be positive iff beta < 1"
        );
    }
}

#[test]
fn pack_rimless_no_fixed_point_uphill() {
    let root = active_root();
    let pack = ReflexFixturePack::load(&root).expect("load pack");
    let f7 = pack.get("reflex-07-rimless-wheel").expect("f7");
    let g: f64 = f7.input("g_m_s2").expect("g").parse().expect("f64");
    let uphill: f64 = f7
        .input("uphill_gamma_rad")
        .expect("uphill")
        .parse()
        .expect("f64");
    assert!(uphill < 0.0);
    assert!(
        rimless_wheel_fixed_point(8, 1.0, uphill, g).is_none(),
        "uphill slope (b < 0) must yield no positive fixed point"
    );
    assert!(
        rimless_wheel_fixed_point(8, 0.5, 0.0, g).is_none(),
        "flat slope (b = 0) must yield no positive fixed point"
    );
}

#[test]
fn pack_rimless_two_instances() {
    let root = active_root();
    let pack = ReflexFixturePack::load(&root).expect("load pack");
    let f7 = pack.get("reflex-07-rimless-wheel").expect("f7");
    let spokes: u32 = f7.input("spokes").expect("spokes").parse().expect("u32");
    let g: f64 = f7.input("g_m_s2").expect("g").parse().expect("f64");

    // Instance (a): GB-27 / N22-KA (l = 0.5 m, gamma = 4 deg, g = 9.81 m/s^2).
    let l_a: f64 = f7.input("inst_a_l_m").expect("la").parse().expect("f64");
    let gamma_a_deg: f64 = f7
        .input("inst_a_gamma_deg")
        .expect("ga")
        .parse()
        .expect("f64");
    let (c2_a, wsq_a, w_a) = rimless_wheel_fixed_point(spokes, l_a, gamma_a_deg.to_radians(), g)
        .expect("instance (a) fixed point");
    assert!((c2_a - 0.5).abs() < 1e-15, "8-spoke multiplier must be 1/2");
    let want_wsq_a = f7.expected_f64("inst_a_omega_sq").expect("wsq_a");
    let want_w_a = f7.expected_f64("inst_a_omega").expect("w_a");
    assert!(
        (wsq_a - want_wsq_a).abs() / want_wsq_a < 1e-6,
        "instance (a) omega*^2 {wsq_a:.8} differs from {want_wsq_a}"
    );
    assert!(
        (w_a - want_w_a).abs() / want_w_a < 1e-6,
        "instance (a) omega* {w_a:.8} differs from {want_w_a}"
    );
    assert_printed_decimals(
        "inst_a_omega_sq",
        wsq_a,
        f7.expected_field("inst_a_omega_sq").expect("s"),
    );
    assert_printed_decimals(
        "inst_a_omega",
        w_a,
        f7.expected_field("inst_a_omega").expect("s"),
    );

    // Instance (b): N22c-35 / N22c-38 (l = 1.0 m, gamma = 0.08 rad, g = 9.81 m/s^2)
    // through the exact same formula function.
    let l_b: f64 = f7.input("inst_b_l_m").expect("lb").parse().expect("f64");
    let gamma_b: f64 = f7
        .input("inst_b_gamma_rad")
        .expect("gb")
        .parse()
        .expect("f64");
    let (c2_b, wsq_b, _) =
        rimless_wheel_fixed_point(spokes, l_b, gamma_b, g).expect("instance (b) fixed point");
    assert!((c2_b - 0.5).abs() < 1e-15);
    assert_printed_decimals(
        "inst_b_omega_sq",
        wsq_b,
        f7.expected_field("inst_b_omega_sq").expect("s"),
    );
}

#[test]
fn pack_every_fixture_has_mutant() {
    let root = active_root();
    let pack = ReflexFixturePack::load(&root).expect("load pack");
    let gates = GateRegistry::load(&root).expect("load registries/gates.toml");
    let cx = Counterexamples::load(&root)
        .expect("load counterexamples.toml")
        .0;
    validate_pack_against_registries(&pack, &gates, &cx)
        .expect("every fixture must name a valid registered mutant and activation gate");

    // Negative control 1: dropping mutant fails validation.
    let mut no_mutant = pack.clone();
    no_mutant.fixtures[0].negative_control.mutant.clear();
    let err_m = validate_pack_against_registries(&no_mutant, &gates, &cx)
        .expect_err("missing mutant must fail");
    assert!(
        err_m.message.contains("mutant"),
        "expected mutant error, got: {err_m}"
    );

    // Negative control 2: dropping activation gate fails validation.
    let mut no_gate = pack.clone();
    no_gate.fixtures[0].activates.gates.clear();
    let err_g = validate_pack_against_registries(&no_gate, &gates, &cx)
        .expect_err("missing activation gate must fail");
    assert!(
        err_g.message.contains("gate"),
        "expected gate error, got: {err_g}"
    );

    // Negative control 3: unregistered activation gate fails validation.
    let mut bad_gate = pack.clone();
    bad_gate.fixtures[0].activates.gates = vec!["GATE-DOES-NOT-EXIST-99".to_owned()];
    let err_bg = validate_pack_against_registries(&bad_gate, &gates, &cx)
        .expect_err("unregistered activation gate must fail");
    assert!(
        err_bg.message.contains("GATE-DOES-NOT-EXIST-99"),
        "expected unregistered gate id in error, got: {err_bg}"
    );

    // Negative control 4: mismatched CX plant id fails validation.
    let mut bad_cx = pack;
    let cx_fx = bad_cx
        .fixtures
        .iter_mut()
        .find(|f| !f.negative_control.cx.is_empty())
        .expect("fixture citing CX");
    cx_fx.negative_control.mutant = "N22c-99:nonexistent_plant".to_owned();
    let err_cx = validate_pack_against_registries(&bad_cx, &gates, &cx)
        .expect_err("unregistered CX plant must fail");
    assert!(
        err_cx.message.contains("N22c-99:nonexistent_plant"),
        "expected mismatched mutant id in error, got: {err_cx}"
    );
}

#[test]
fn pack_negative_parse_surfaces_errors_without_drop_panic() {
    let root = active_root();
    let pack = ReflexFixturePack::load(&root).expect("load pack");

    // Required [expected] keys are exposed uniformly through `expected_field`.
    for fx in &pack.fixtures {
        assert_eq!(
            fx.expected_field("value"),
            Some(fx.expected.value.as_str()),
            "{}: expected_field(\"value\") mismatch",
            fx.id
        );
        assert_eq!(
            fx.expected_field("unit"),
            Some(fx.expected.unit.as_str()),
            "{}: expected_field(\"unit\") mismatch",
            fx.id
        );
        assert_eq!(
            fx.expected_field("tolerance"),
            Some(fx.expected.tolerance.as_str()),
            "{}: expected_field(\"tolerance\") mismatch",
            fx.id
        );
        assert_eq!(
            fx.expected_field("exactness"),
            Some(fx.expected.exactness.as_str()),
            "{}: expected_field(\"exactness\") mismatch",
            fx.id
        );
    }

    let sample_path = root
        .join(REFLEX_FIXTURES_DIR_REL)
        .join("02_gauge_scoring.toml");
    let sample = fs::read_to_string(&sample_path).expect("read sample fixture");

    // 1. Unknown key in top-level table (inserted before `[activates]`).
    let top_unknown = sample.replacen("[activates]", "bogus_top_key = \"nope\"\n\n[activates]", 1);
    let err_top = parse_handfixture_str(&top_unknown, "top_unknown.toml")
        .expect_err("top-level unknown key must return Err without Fields::drop panic");
    assert!(
        err_top.message.contains("bogus_top_key"),
        "expected bogus_top_key in error, got: {err_top}"
    );

    // 2. Unknown key in `[activates]` table.
    let act_unknown = sample.replacen(
        "gates = [\"GATE-REFLEX-03\"]",
        "gates = [\"GATE-REFLEX-03\"]\nbogus_act_key = \"nope\"",
        1,
    );
    let err_act = parse_handfixture_str(&act_unknown, "act_unknown.toml")
        .expect_err("[activates] unknown key must return Err without Fields::drop panic");
    assert!(
        err_act.message.contains("bogus_act_key"),
        "expected bogus_act_key in error, got: {err_act}"
    );

    // 3. Unknown key appended inside `[negative_control]` (reproduces VioletFox rework case).
    let nc_unknown = format!("{sample}\nunregistered_key = \"planted\"\n");
    let err_nc = parse_handfixture_str(&nc_unknown, "nc_unknown.toml")
        .expect_err("[negative_control] unknown key must return Err without Fields::drop panic");
    assert!(
        err_nc.message.contains("unregistered_key"),
        "expected unregistered_key in error, got: {err_nc}"
    );

    // 4. Value-level rejections inside top, `[activates]`, `[expected]`, and `[negative_control]`
    // must all disarm their `Fields` guards via `Fields::fail` instead of panicking in debug Drop.
    let cases = [
        (
            "bad_origin.toml",
            sample.replace("origin = \"analytic\"", "origin = \"oracle\""),
            "origin",
        ),
        (
            "empty_gates.toml",
            sample.replace("gates = [\"GATE-REFLEX-03\"]", "gates = []"),
            "activates.gates",
        ),
        (
            "bad_exactness.toml",
            sample.replace("exactness = \"exact-rational\"", "exactness = \"approx\""),
            "expected.exactness",
        ),
        (
            "empty_mutant.toml",
            sample.replace(
                "mutant = \"N22a-02:score_with_similarity_fit\"",
                "mutant = \"\"",
            ),
            "negative_control.mutant",
        ),
    ];
    for (fname, bad_doc, needle) in cases {
        let err = parse_handfixture_str(&bad_doc, fname)
            .expect_err("malformed fixture must return Err without Fields::drop panic");
        assert!(
            err.message.contains(needle),
            "{fname}: expected `{needle}` in error, got: {err}"
        );
    }
}
