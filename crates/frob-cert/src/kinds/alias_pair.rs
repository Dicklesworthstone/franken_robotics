//! Independent exact exclusion checker for the three-tick docking alias-pair profile (BD-132).

use super::common::{ensure, rational_slash_json, rej, rejected, req_arr, required_named, str_at};
pub use super::finite_game::{
    CHART, CLOCKS, COMMAND_BOUND_INTERVAL_CHART, FRAME, HORIZON, PORTS, PRIMITIVE_EQUATIONS,
    PROFILE, QUANTIFIERS, READING_ERROR_INTERVAL_CHART,
};
use super::finite_game::{
    DockingDomain, MAX_WORLDS, bind_docking_statement, check_docking_shape, le, parse_docking_game,
    scalar,
};
use crate::json::JsonValue;
use crate::kinds::lp_farkas::ExactWork;
use crate::kinds::registry::{CheckOutcome, CheckVerdict, Checker};
use crate::kinds::rules::RuleId;
use crate::limits::{COMPILED_LIMITS, Limits};
use crate::rational::Rational;
use crate::schema::{Bundle, RuleRejection};

pub const PAYLOAD_SCHEMA: &str = "frob.cert.payload.alias-pair/1";
const UNKNOWN_MSG: &str = "field is outside the three-tick docking alias-pair profile";
const WITNESS_KEYS: &[&str] = &["gain_a", "gain_b", "reason", "probe", "shared_reading"];

pub(crate) struct AliasPairChecker;
pub(crate) static CHECKER: AliasPairChecker = AliasPairChecker;

impl Checker for AliasPairChecker {
    fn kind(&self) -> &'static str {
        "alias-pair"
    }
    fn version(&self) -> u32 {
        1
    }
    fn check(&self, payload: &JsonValue) -> CheckVerdict {
        match recompute_alias_pair(payload, &COMPILED_LIMITS) {
            Ok(_) => CheckVerdict::Accept,
            Err(e) => rejected(e).verdict,
        }
    }
    fn check_bundle(&self, bundle: &Bundle, limits: &Limits) -> CheckOutcome {
        match check_shape(&bundle.proof.payload)
            .and_then(|()| bind_docking_statement(bundle, limits, "family-exclusion", UNKNOWN_MSG))
            .and_then(|domain| {
                recompute_alias_pair_on_domain(&bundle.proof.payload, &domain, limits)
            }) {
            Ok(v) => CheckOutcome {
                verdict: CheckVerdict::Accept,
                path: "proof.payload".into(),
                recomputed_values: Some(v),
            },
            Err(e) => rejected(e),
        }
    }
}

fn check_shape(payload: &JsonValue) -> Result<(), RuleRejection> {
    check_docking_shape(
        payload,
        PAYLOAD_SCHEMA,
        "witness",
        WITNESS_KEYS,
        true,
        UNKNOWN_MSG,
    )
}

fn abs_r(x: &Rational) -> Rational {
    if x.num().is_negative() {
        x.negate()
    } else {
        x.clone()
    }
}

fn clamp_r(
    a: &Rational,
    b: &Rational,
    pick_max: bool,
    w: &mut ExactWork,
    p: &str,
) -> Result<Rational, RuleRejection> {
    Ok(if le(a, b, w, p)? == pick_max {
        b.clone()
    } else {
        a.clone()
    })
}

fn inv_r(g: &Rational, p: &str) -> Result<Rational, RuleRejection> {
    g.recip().map_err(|_| {
        rej(
            RuleId::AliasPairCheckFailed,
            p,
            "non-invertible denominator",
        )
    })
}

/// Independently recomputes the exact infimum lower bound on worst-case rest-terminal
/// (`v[3] == 0`) position error `|x[3] - 1|` for the selected pair `(ga, gb)` at this
/// fixed docking point `(bound, error, arrival, merged)`, under `ExactWork` limits.
///
/// - When observations are merged, packets arrive after tick 1 (`!on_time`), or no admissible
///   probe separates the pair (`(gb - ga) * U <= 2 * eps`), every causal policy must share
///   `(u[0], u[1])` across both worlds, yielding `max((gb - ga) / (ga + gb), 1 - 2 * ga * U)`.
/// - Otherwise (`0 <= p_sep = 2 * eps / (gb - ga) < U`), compares the best aliasing probe
///   `|p| <= p_sep` against the infimum over strictly separating probes `p in (p_sep, U]`:
///   `E_sep(p) = max(0, 1 - ga * (p + U), gb * (2 * p - U) - 1)`, minimized over `[p_sep, U]` at
///   `p_clamp = clamp((2 + (gb - ga) * U) / (ga + 2 * gb), p_sep, U)`.
#[allow(clippy::too_many_arguments)]
fn rest_terminal_error_lb(
    ga: &Rational,
    gb: &Rational,
    dg: &Rational,
    bound: &Rational,
    two_eps: &Rational,
    on_time: bool,
    merged: bool,
    w: &mut ExactWork,
    p: &str,
) -> Result<Rational, RuleRejection> {
    let one = Rational::one();
    let sum_g = w.add(ga, gb, p)?;
    let shared_unconstrained = w.mul(dg, &inv_r(&sum_g, p)?, p)?;

    let max_sep_lhs = w.mul(dg, bound, p)?;
    if merged || !on_time || le(&max_sep_lhs, two_eps, w, p)? {
        let two_u = w.add(bound, bound, p)?;
        let ga_two_u = w.mul(ga, &two_u, p)?;
        let cap_lb = w.sub(&one, &ga_two_u, p)?;
        return clamp_r(&shared_unconstrained, &cap_lb, true, w, p);
    }

    // Strictly separating approximate probes exist: `0 <= p_sep = 2 * eps / (gb - ga) < U`.
    let p_sep = w.mul(two_eps, &inv_r(dg, p)?, p)?;

    // Best aliasing probe `|p| <= p_sep`: shared `s in [-(U + p_sep), U + p_sep]`.
    let s_alias_max = w.add(bound, &p_sep, p)?;
    let ga_s_alias = w.mul(ga, &s_alias_max, p)?;
    let alias_cap_lb = w.sub(&one, &ga_s_alias, p)?;
    let lb_alias = clamp_r(&shared_unconstrained, &alias_cap_lb, true, w, p)?;

    // Infimum over strictly separating probes `p in (p_sep, U]`:
    // `E_sep(p) = max(0, 1 - ga * (p + U), gb * (2 * p - U) - 1)`.
    let two = Rational::from_i64(2);
    let p_star_num = w.add(&two, &max_sep_lhs, p)?;
    let two_gb = w.add(gb, gb, p)?;
    let p_star_den = w.add(ga, &two_gb, p)?;
    let p_star = w.mul(&p_star_num, &inv_r(&p_star_den, p)?, p)?;
    let p_lo_clamped = clamp_r(&p_star, &p_sep, true, w, p)?;
    let p_clamp = clamp_r(&p_lo_clamped, bound, false, w, p)?;

    let p_plus_u = w.add(&p_clamp, bound, p)?;
    let ga_term = w.mul(ga, &p_plus_u, p)?;
    let f_dec = w.sub(&one, &ga_term, p)?;

    let two_p = w.add(&p_clamp, &p_clamp, p)?;
    let two_p_minus_u = w.sub(&two_p, bound, p)?;
    let gb_term = w.mul(gb, &two_p_minus_u, p)?;
    let f_inc = w.sub(&gb_term, &one, p)?;

    let zero = Rational::zero();
    let lb_sep_0 = clamp_r(&zero, &f_dec, true, w, p)?;
    let lb_sep = clamp_r(&lb_sep_0, &f_inc, true, w, p)?;

    clamp_r(&lb_alias, &lb_sep, false, w, p)
}

fn probe_interval_for_gain(
    g: &Rational,
    bound: &Rational,
    half: &Rational,
    w: &mut ExactWork,
    p: &str,
) -> Result<(Rational, Rational), RuleRejection> {
    let inv = inv_r(g, p)?;
    let lo2 = w.sub(&inv, bound, p)?;
    let hi2 = w.add(&inv, bound, p)?;
    let lo1 = w.mul(&lo2, half, p)?;
    let hi1 = w.mul(&hi2, half, p)?;
    let lo_tmp = clamp_r(&bound.negate(), &lo1, true, w, p)?;
    let lo = clamp_r(&lo_tmp, &lo2, true, w, p)?;
    let hi_tmp = clamp_r(bound, &hi1, false, w, p)?;
    let hi = clamp_r(&hi_tmp, &hi2, false, w, p)?;
    Ok((lo, hi))
}

fn recompute_alias_pair_on_domain(
    payload: &JsonValue,
    domain: &DockingDomain,
    limits: &Limits,
) -> Result<JsonValue, RuleRejection> {
    check_shape(payload)?;
    let g_val = required_named(payload, "game", "proof.payload.game")?;
    let sup = req_arr(
        required_named(g_val, "gain_support", "proof.payload.game.gain_support")?,
        "proof.payload.game.gain_support",
    )?;
    ensure!(sup.len() >= 2 => AliasPairCheckFailed, "proof.payload.game.gain_support", "alias-pair requires at least two distinct gains");
    ensure!(sup.len() <= MAX_WORLDS => LimitsExceeded, "proof.payload.game.gain_support", "too many worlds");
    let extra_entries = usize::from(!matches!(domain, DockingDomain::Fixed)) * 2;
    ensure!(sup.len() + 16 + extra_entries <= limits.max_numeric_entries.min(COMPILED_LIMITS.max_numeric_entries) =>
        LimitsExceeded, "proof.payload", "alias-pair payload exceeds the numeric-entry limit");
    let mut w = ExactWork::new(limits);
    let game = parse_docking_game(g_val, &mut w, RuleId::AliasPairCheckFailed)?;
    domain.validate_bounds_and_contains(&game, &mut w, RuleId::AliasPairCheckFailed)?;
    let merged = str_at(g_val, "observation_channel") == Some("merged");

    let wit = required_named(payload, "witness", "proof.payload.witness")?;
    let wp = "proof.payload.witness";
    let ga = scalar(wit, "gain_a", wp, &mut w)?;
    let gb = scalar(wit, "gain_b", wp, &mut w)?;
    let probe = scalar(wit, "probe", wp, &mut w)?;
    let shared = scalar(wit, "shared_reading", wp, &mut w)?;
    let reason = str_at(wit, "reason").unwrap_or("");
    ensure!(game.gains.contains(&ga) && game.gains.contains(&gb) => AliasPairCheckFailed, wp, "witness gains must belong to gain_support");
    let dg = w.sub(&gb, &ga, wp)?;
    ensure!(dg.num().is_positive() => AliasPairCheckFailed, wp, "witness requires strictly ordered gain_a < gain_b");

    // Exclusion is hardest at the upper `command_bound` endpoint (including open upper limits)
    // and at the lower `reading_error` endpoint. Check the full interval independently from the
    // primitive equations at that hardest endpoint without trusting any producer threshold.
    let (hard_bound, hard_error, empty_allow_eq) = match domain {
        DockingDomain::Fixed => (&game.bound, &game.error, false),
        DockingDomain::CommandBound { hi, hi_closed, .. } => (hi, &game.error, !*hi_closed),
        DockingDomain::ReadingError { lo, .. } => (&game.bound, lo, false),
    };

    let (lo_a, hi_a) = probe_interval_for_gain(&ga, hard_bound, &game.half, &mut w, wp)?;
    let (lo_b, hi_b) = probe_interval_for_gain(&gb, hard_bound, &game.half, &mut w, wp)?;
    let p_lo = clamp_r(&lo_a, &lo_b, true, &mut w, wp)?;
    let p_hi = clamp_r(&hi_a, &hi_b, false, &mut w, wp)?;
    let p_gap = w.sub(&p_lo, &p_hi, wp)?;
    let p_strictly_empty = p_gap.is_positive();
    let p_empty_for_cell = p_strictly_empty || (empty_allow_eq && p_gap.is_zero());

    let two_hard_eps = w.add(hard_error, hard_error, wp)?;
    let residual = match reason {
        "empty-probe-intersection" => {
            ensure!(p_empty_for_cell => AliasPairCheckFailed, wp, "feasible probe intersection for (gain_a, gain_b) is non-empty on claimed domain");
            ensure!(probe == Rational::zero() && shared == Rational::zero() => AliasPairCheckFailed, wp, "empty-probe-intersection requires zero probe and shared_reading");
            Rational::zero()
        }
        "late-packet" | "merged-observations" => {
            if reason == "late-packet" {
                ensure!(!le(&game.arrival, &Rational::one(), &mut w, wp)? => AliasPairCheckFailed, wp, "packet arrives on time (<= 1); late-packet exclusion invalid");
            } else {
                ensure!(merged => AliasPairCheckFailed, wp, "merged-observations requires game.observation_channel == \"merged\"");
            }
            ensure!(le(&hard_bound.negate(), &probe, &mut w, wp)? && le(&probe, hard_bound, &mut w, wp)? => AliasPairCheckFailed, wp, "witness probe outside command_bound");
            if !p_strictly_empty {
                ensure!(le(&p_lo, &probe, &mut w, wp)? && le(&probe, &p_hi, &mut w, wp)? => AliasPairCheckFailed, wp, "witness probe outside joint probe interval");
            }
            let va = w.mul(&ga, &probe, wp)?;
            let vb = w.mul(&gb, &probe, wp)?;
            let vsum = w.add(&va, &vb, wp)?;
            let mid = w.mul(&vsum, &game.half, wp)?;
            ensure!(shared == mid => AliasPairCheckFailed, wp, "shared_reading must equal canonical midpoint");
            Rational::zero()
        }
        "observation-overlap" => {
            ensure!(!p_strictly_empty => AliasPairCheckFailed, wp, "probe intersection is empty; use empty-probe-intersection");
            let (mut all_lo, mut all_hi) = (p_lo, p_hi);
            for g in &game.gains {
                let (gl, gh) = probe_interval_for_gain(g, hard_bound, &game.half, &mut w, wp)?;
                all_lo = clamp_r(&all_lo, &gl, true, &mut w, wp)?;
                all_hi = clamp_r(&all_hi, &gh, false, &mut w, wp)?;
            }
            ensure!(le(&all_lo, &all_hi, &mut w, wp)? => AliasPairCheckFailed, wp, "full-game probe intersection is empty");
            let max_p = clamp_r(&abs_r(&all_lo), &abs_r(&all_hi), true, &mut w, wp)?;
            let dg_p = w.mul(&dg, &max_p, wp)?;
            let res = w.sub(&dg_p, &two_hard_eps, wp)?;
            ensure!(!res.num().is_positive() => AliasPairCheckFailed, wp, "gains are strictly separable; exclusion claim is false");
            ensure!(le(&all_lo, &probe, &mut w, wp)? && le(&probe, &all_hi, &mut w, wp)? && abs_r(&probe) == max_p =>
                AliasPairCheckFailed, wp, "witness probe must attain max |p| in the feasible probe interval at the hardest endpoint");
            let va = w.mul(&ga, &probe, wp)?;
            let vb = w.mul(&gb, &probe, wp)?;
            let da = abs_r(&w.sub(&shared, &va, wp)?);
            let db = abs_r(&w.sub(&shared, &vb, wp)?);
            ensure!(le(&da, hard_error, &mut w, wp)? && le(&db, hard_error, &mut w, wp)? =>
                AliasPairCheckFailed, wp, "shared_reading does not lie in both worlds' reading intervals at the hardest endpoint");
            res
        }
        _ => {
            return Err(rej(
                RuleId::AliasPairCheckFailed,
                format!("{wp}.reason"),
                "unknown alias-pair exclusion reason",
            ));
        }
    };

    let two_rep_eps = w.add(&game.error, &game.error, wp)?;
    let err_lb = rest_terminal_error_lb(
        &ga,
        &gb,
        &dg,
        &game.bound,
        &two_rep_eps,
        game.arrived[0],
        merged,
        &mut w,
        wp,
    )?;

    let Some((parameter, lo, hi, lo_closed, hi_closed)) = domain.interval_meta() else {
        return Ok(JsonValue::Obj(vec![
            ("gain_a".into(), rational_slash_json(&ga)),
            ("gain_b".into(), rational_slash_json(&gb)),
            ("probe".into(), rational_slash_json(&probe)),
            ("reason".into(), JsonValue::Str(reason.to_owned())),
            ("separation_residual".into(), rational_slash_json(&residual)),
            ("shared_reading".into(), rational_slash_json(&shared)),
            (
                "worst_case_position_error_lb".into(),
                rational_slash_json(&err_lb),
            ),
        ]));
    };

    // Exact cell-wide infimum: `E(U)` is non-increasing and left-continuous in `U` (so
    // `inf E = E(hi)` on both closed and open upper `command_bound` intervals), and `E(eps)`
    // is non-decreasing and right-continuous in `eps` (so `inf E = E(lo)` on `reading_error`
    // intervals).
    let cell_err_lb = rest_terminal_error_lb(
        &ga,
        &gb,
        &dg,
        hard_bound,
        &two_hard_eps,
        game.arrived[0],
        merged,
        &mut w,
        wp,
    )?;
    Ok(JsonValue::Obj(vec![
        (
            "cell_worst_case_position_error_lb".into(),
            rational_slash_json(&cell_err_lb),
        ),
        (
            "domain_closed".into(),
            JsonValue::Arr(vec![JsonValue::Bool(lo_closed), JsonValue::Bool(hi_closed)]),
        ),
        ("domain_hi".into(), rational_slash_json(hi)),
        ("domain_lo".into(), rational_slash_json(lo)),
        ("domain_parameter".into(), JsonValue::Str(parameter.into())),
        ("gain_a".into(), rational_slash_json(&ga)),
        ("gain_b".into(), rational_slash_json(&gb)),
        ("probe".into(), rational_slash_json(&probe)),
        ("reason".into(), JsonValue::Str(reason.to_owned())),
        ("separation_residual".into(), rational_slash_json(&residual)),
        ("shared_reading".into(), rational_slash_json(&shared)),
        (
            "worst_case_position_error_lb".into(),
            rational_slash_json(&err_lb),
        ),
    ]))
}

pub fn recompute_alias_pair(
    payload: &JsonValue,
    limits: &Limits,
) -> Result<JsonValue, RuleRejection> {
    recompute_alias_pair_on_domain(payload, &DockingDomain::Fixed, limits)
}
