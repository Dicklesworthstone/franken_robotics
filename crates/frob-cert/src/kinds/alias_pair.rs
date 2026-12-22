//! Independent exact exclusion checker for the three-tick docking alias-pair profile (BD-132).

use super::common::{ensure, rational_slash_json, rej, rejected, req_arr, required_named, str_at};
pub use super::finite_game::{
    CHART, CLOCKS, FRAME, HORIZON, PORTS, PRIMITIVE_EQUATIONS, PROFILE, QUANTIFIERS,
};
use super::finite_game::{
    MAX_WORLDS, bind_docking_statement, check_docking_shape, le, parse_docking_game, scalar,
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
            .and_then(|()| recompute_alias_pair(&bundle.proof.payload, limits))
        {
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
    g.recip()
        .map_err(|_| rej(RuleId::AliasPairCheckFailed, p, "non-invertible gain"))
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

pub fn recompute_alias_pair(
    payload: &JsonValue,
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
    let mut w = ExactWork::new(limits);
    let game = parse_docking_game(g_val, &mut w, RuleId::AliasPairCheckFailed)?;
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

    let (lo_a, hi_a) = probe_interval_for_gain(&ga, &game.bound, &game.half, &mut w, wp)?;
    let (lo_b, hi_b) = probe_interval_for_gain(&gb, &game.bound, &game.half, &mut w, wp)?;
    let p_lo = clamp_r(&lo_a, &lo_b, true, &mut w, wp)?;
    let p_hi = clamp_r(&hi_a, &hi_b, false, &mut w, wp)?;
    let p_empty = !le(&p_lo, &p_hi, &mut w, wp)?;

    let two_eps = w.add(&game.error, &game.error, wp)?;
    let residual = match reason {
        "empty-probe-intersection" => {
            ensure!(p_empty => AliasPairCheckFailed, wp, "feasible probe intersection for (gain_a, gain_b) is non-empty");
            ensure!(probe == Rational::zero() && shared == Rational::zero() => AliasPairCheckFailed, wp, "empty-probe-intersection requires zero probe and shared_reading");
            Rational::zero()
        }
        "late-packet" | "merged-observations" => {
            if reason == "late-packet" {
                ensure!(!le(&game.arrival, &Rational::one(), &mut w, wp)? => AliasPairCheckFailed, wp, "packet arrives on time (<= 1); late-packet exclusion invalid");
            } else {
                ensure!(merged => AliasPairCheckFailed, wp, "merged-observations requires game.observation_channel == \"merged\"");
            }
            ensure!(le(&game.bound.negate(), &probe, &mut w, wp)? && le(&probe, &game.bound, &mut w, wp)? => AliasPairCheckFailed, wp, "witness probe outside command_bound");
            if !p_empty {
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
            ensure!(!p_empty => AliasPairCheckFailed, wp, "probe intersection is empty; use empty-probe-intersection");
            let (mut all_lo, mut all_hi) = (p_lo, p_hi);
            for g in &game.gains {
                let (gl, gh) = probe_interval_for_gain(g, &game.bound, &game.half, &mut w, wp)?;
                all_lo = clamp_r(&all_lo, &gl, true, &mut w, wp)?;
                all_hi = clamp_r(&all_hi, &gh, false, &mut w, wp)?;
            }
            ensure!(le(&all_lo, &all_hi, &mut w, wp)? => AliasPairCheckFailed, wp, "full-game probe intersection is empty");
            let max_p = clamp_r(&abs_r(&all_lo), &abs_r(&all_hi), true, &mut w, wp)?;
            let dg_p = w.mul(&dg, &max_p, wp)?;
            let res = w.sub(&dg_p, &two_eps, wp)?;
            ensure!(!res.num().is_positive() => AliasPairCheckFailed, wp, "gains are strictly separable; exclusion claim is false");
            ensure!(le(&all_lo, &probe, &mut w, wp)? && le(&probe, &all_hi, &mut w, wp)? && abs_r(&probe) == max_p =>
                AliasPairCheckFailed, wp, "witness probe must attain max |p| in the feasible probe interval");
            let va = w.mul(&ga, &probe, wp)?;
            let vb = w.mul(&gb, &probe, wp)?;
            let da = abs_r(&w.sub(&shared, &va, wp)?);
            let db = abs_r(&w.sub(&shared, &vb, wp)?);
            ensure!(le(&da, &game.error, &mut w, wp)? && le(&db, &game.error, &mut w, wp)? =>
                AliasPairCheckFailed, wp, "shared_reading does not lie in both worlds' reading intervals");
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

    let sum_g = w.add(&ga, &gb, wp)?;
    let err_lb = w.mul(&dg, &inv_r(&sum_g, wp)?, wp)?;
    Ok(JsonValue::Obj(vec![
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
