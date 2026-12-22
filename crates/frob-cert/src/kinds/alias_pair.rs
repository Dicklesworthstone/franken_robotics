//! Independent exact exclusion checker for the three-tick docking alias-pair profile (BD-132).

use super::common::{
    MISSION_QUANTIFIERS, closed, closed_all, ensure, is_fixed_singleton_cell,
    is_fixed_singleton_domain, rational_slash_json, rej, rejected, req_arr, required_named,
    same_canon, str_at,
};
use crate::json::{JsonValue, parse_canonical};
use crate::kinds::lp_farkas::ExactWork;
use crate::kinds::registry::{CheckOutcome, CheckVerdict, Checker};
use crate::kinds::rules::RuleId;
use crate::limits::{COMPILED_LIMITS, Limits};
use crate::rational::Rational;
use crate::schema::{Bundle, RuleRejection};

pub const PAYLOAD_SCHEMA: &str = "frob.cert.payload.alias-pair/1";
pub const PROFILE: &str = "three-tick-docking";
pub const FRAME: &str = "docking rail 1D, +x toward dock";
pub const CHART: &str = "fixed three-tick docking design";
pub const HORIZON: &str = "three-unit-ticks";
pub const CLOCKS: &[&str] = &["docking-clock"];
pub const PORTS: &[&str] = &["actuator"];
pub const QUANTIFIERS: &[&str] = MISSION_QUANTIFIERS;
pub const PRIMITIVE_EQUATIONS: &[&str] = &[
    "v[k+1] = v[k] + gain*u[k]",
    "x[k+1] = x[k] + v[k] + gain*u[k]/2",
    "reading = v[1] + error",
    "abs(u[k]) <= command_bound",
    "x[3] == 1",
    "v[3] == 0",
];
const UNKNOWN_MSG: &str = "field is outside the three-tick docking alias-pair profile";
const REQUIRED_GAME_KEYS: &[&str] = &[
    "gain_support",
    "gain_persistence",
    "command_bound",
    "reading_error",
    "packet_sample_time",
    "packet_arrival_time",
    "initial_position",
    "initial_velocity",
    "terminal_position",
    "terminal_velocity",
    "terminal_comparator",
];
const ALLOWED_GAME_KEYS: &[&str] = &[
    "gain_support",
    "gain_persistence",
    "command_bound",
    "reading_error",
    "packet_sample_time",
    "packet_arrival_time",
    "initial_position",
    "initial_velocity",
    "terminal_position",
    "terminal_velocity",
    "terminal_comparator",
    "observation_channel",
];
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
        match bind_statement(bundle, limits)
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

pub(crate) fn validate_raw_domain(domain: &JsonValue, path: &str) -> Result<(), RuleRejection> {
    closed_all(domain, &["chart", "cell"], path, UNKNOWN_MSG)?;
    let cell = required_named(domain, "cell", path)?;
    closed_all(
        cell,
        &["lo", "hi", "closed"],
        &format!("{path}.cell"),
        UNKNOWN_MSG,
    )?;
    ensure!(str_at(domain, "chart") == Some(CHART) && is_fixed_singleton_cell(cell) =>
        KindOutOfScope, path, "alias-pair proves exclusion for one fixed docking design [0,0]");
    Ok(())
}

fn check_shape(payload: &JsonValue) -> Result<(), RuleRejection> {
    closed_all(
        payload,
        &["schema", "profile", "game", "witness"],
        "proof.payload",
        UNKNOWN_MSG,
    )?;
    ensure!(str_at(payload, "schema") == Some(PAYLOAD_SCHEMA) => SchemaUnknown,
        "proof.payload.schema", "expected frob.cert.payload.alias-pair/1");
    ensure!(str_at(payload, "profile") == Some(PROFILE) => KindOutOfScope,
        "proof.payload.profile", "only three-tick docking is supported");
    let game = required_named(payload, "game", "proof.payload.game")?;
    closed(game, ALLOWED_GAME_KEYS, "proof.payload.game", UNKNOWN_MSG)?;
    for key in REQUIRED_GAME_KEYS {
        required_named(game, key, &format!("proof.payload.game.{key}"))?;
    }
    ensure!(str_at(game, "gain_persistence") == Some("fixed-per-execution")
        && str_at(game, "terminal_comparator") == Some("==") =>
        KindOutOfScope, "proof.payload.game", "persistent gain and exact terminal equalities required");
    if let Some(ch) = game.get("observation_channel") {
        ensure!(ch.as_str() == Some("merged") => KindOutOfScope,
            "proof.payload.game.observation_channel", "observation_channel may only be \"merged\"");
    }
    let witness = required_named(payload, "witness", "proof.payload.witness")?;
    closed_all(witness, WITNESS_KEYS, "proof.payload.witness", UNKNOWN_MSG)
}

fn bind_statement(bundle: &Bundle, limits: &Limits) -> Result<(), RuleRejection> {
    check_shape(&bundle.proof.payload)?;
    ensure!(
        bundle.claim.kind == "family-exclusion"
            && bundle.claim.horizon == HORIZON
            && bundle.claim.quantifiers.iter().map(String::as_str).eq(QUANTIFIERS.iter().copied())
            && bundle.claim.cost_bounds.is_none()
            && bundle.claim.unresolved_mass.is_none()
            && bundle.assumptions.is_empty()
            && bundle.lineage.alpha_spend.is_empty()
        => KindOutOfScope, "claim",
        "alias-pair v1 requires three-tick docking family-exclusion under the causal mission prefix"
    );
    ensure!(
        bundle.proof.side_conditions.is_empty()
            && bundle.proof.required_side_conditions.is_empty()
            && bundle.proof.primitive_equations.iter().map(String::as_str).eq(PRIMITIVE_EQUATIONS.iter().copied())
            && bundle.proof.equations_dag.is_none()
        => SideConditionRejected, "proof.primitive_equations",
        "only the declared three-tick docking equations are checked"
    );
    ensure!(
        bundle.definitions.units == "SI"
            && bundle.definitions.frame == FRAME
            && bundle.definitions.clocks.iter().map(JsonValue::as_str).eq(CLOCKS.iter().copied().map(Some))
            && bundle.definitions.ports_ordered.iter().map(String::as_str).eq(PORTS.iter().copied())
        => FieldType, "definitions", "docking alias-pair fixes SI frame, docking-clock, and actuator port"
    );
    let query = parse_canonical(bundle.query.bytes.as_bytes(), limits)
        .map_err(|e| rej(RuleId::QueryMismatch, "query.bytes", e.to_string()))?;
    closed_all(
        &query,
        &[
            "schema",
            "model",
            "assumptions",
            "domain",
            "policy_class",
            "quantifiers",
            "statement",
        ],
        "query.bytes",
        UNKNOWN_MSG,
    )?;
    ensure!(
        str_at(&query, "schema") == Some("frob.mission.query/1")
            && str_at(&query, "model") == Some(bundle.plant.model.as_str())
            && req_arr(required_named(&query, "assumptions", "query.assumptions")?, "query.assumptions")?.is_empty()
            && req_arr(required_named(&query, "quantifiers", "query.quantifiers")?, "query.quantifiers")?
                .iter().map(JsonValue::as_str).eq(QUANTIFIERS.iter().copied().map(Some))
        => QueryMismatch, "query.bytes", "query model, quantifiers, or assumptions disagree with bundle"
    );
    let stmt = required_named(&query, "statement", "query.statement")?;
    closed_all(
        stmt,
        &["schema", "profile", "game"],
        "query.statement",
        UNKNOWN_MSG,
    )?;
    for key in ["schema", "profile", "game"] {
        ensure!(same_canon(
            required_named(stmt, key, "query.statement")?,
            required_named(&bundle.proof.payload, key, "proof.payload")?,
        ) => QueryMismatch, format!("proof.payload.{key}"), "alias-pair statement differs from query");
    }
    let pc = required_named(&query, "policy_class", "query.policy_class")?;
    closed_all(
        pc,
        &["kind", "indexing", "decision_makers", "randomization"],
        "query.policy_class",
        UNKNOWN_MSG,
    )?;
    ensure!(
        str_at(pc, "kind") == Some("causal")
            && str_at(pc, "indexing") == Some("nominal-design")
            && pc.get("decision_makers").and_then(JsonValue::as_i64) == Some(1)
            && str_at(pc, "randomization") == Some("none")
        => KindOutOfScope, "query.policy_class", "deterministic single-agent causal policy class required"
    );
    validate_raw_domain(
        required_named(&query, "domain", "query.domain")?,
        "query.domain",
    )?;
    ensure!(is_fixed_singleton_domain(&bundle.domain, CHART) => QueryDomain, "domain",
        "bundle and query must share the fixed docking domain");
    Ok(())
}

fn scalar(
    v: &JsonValue,
    key: &str,
    path: &str,
    work: &mut ExactWork,
) -> Result<Rational, RuleRejection> {
    let p = format!("{path}.{key}");
    work.parse(required_named(v, key, &p)?, &p)
}

fn le(a: &Rational, b: &Rational, work: &mut ExactWork, p: &str) -> Result<bool, RuleRejection> {
    Ok(!work.sub(a, b, p)?.num().is_positive())
}

fn abs_r(x: &Rational) -> Rational {
    if x.num().is_negative() {
        x.negate()
    } else {
        x.clone()
    }
}

fn max_r(
    a: &Rational,
    b: &Rational,
    w: &mut ExactWork,
    p: &str,
) -> Result<Rational, RuleRejection> {
    Ok(if le(a, b, w, p)? {
        b.clone()
    } else {
        a.clone()
    })
}

fn min_r(
    a: &Rational,
    b: &Rational,
    w: &mut ExactWork,
    p: &str,
) -> Result<Rational, RuleRejection> {
    Ok(if le(a, b, w, p)? {
        a.clone()
    } else {
        b.clone()
    })
}

fn inv_r(g: &Rational, p: &str) -> Result<Rational, RuleRejection> {
    g.recip()
        .map_err(|_| rej(RuleId::AliasPairCheckFailed, p, "non-invertible gain"))
}

fn probe_interval_for_gain(
    g: &Rational,
    bound: &Rational,
    w: &mut ExactWork,
    p: &str,
) -> Result<(Rational, Rational), RuleRejection> {
    let inv = inv_r(g, p)?;
    let half = w.parse(&JsonValue::Str("1/2".into()), p)?;
    let lo2 = w.sub(&inv, bound, p)?;
    let hi2 = w.add(&inv, bound, p)?;
    let lo1 = w.mul(&lo2, &half, p)?;
    let hi1 = w.mul(&hi2, &half, p)?;
    let neg_b = bound.negate();
    let lo_tmp = max_r(&neg_b, &lo1, w, p)?;
    let lo = max_r(&lo_tmp, &lo2, w, p)?;
    let hi_tmp = min_r(bound, &hi1, w, p)?;
    let hi = min_r(&hi_tmp, &hi2, w, p)?;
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
    ensure!(sup.len() <= super::finite_game::MAX_WORLDS => LimitsExceeded, "proof.payload.game.gain_support", "too many worlds");
    let mut w = ExactWork::new(limits);
    let gp = "proof.payload.game";
    let mut gains = Vec::with_capacity(sup.len());
    for (i, item) in sup.iter().enumerate() {
        let g = w.parse(item, &format!("{gp}.gain_support[{i}]"))?;
        ensure!(g.num().is_positive() && !gains.iter().any(|x| x == &g) =>
            AliasPairCheckFailed, gp, "gains must be positive and unique");
        gains.push(g);
    }
    let bound = scalar(g_val, "command_bound", gp, &mut w)?;
    let error = scalar(g_val, "reading_error", gp, &mut w)?;
    let sample = scalar(g_val, "packet_sample_time", gp, &mut w)?;
    let arrival = scalar(g_val, "packet_arrival_time", gp, &mut w)?;
    ensure!(
        sample == Rational::one()
            && scalar(g_val, "initial_position", gp, &mut w)? == Rational::zero()
            && scalar(g_val, "initial_velocity", gp, &mut w)? == Rational::zero()
            && scalar(g_val, "terminal_position", gp, &mut w)? == Rational::one()
            && scalar(g_val, "terminal_velocity", gp, &mut w)? == Rational::zero()
        => KindOutOfScope, gp, "fixed sampling t=1, initial (0,0), terminal (1,0) required"
    );
    let half = w.parse(&JsonValue::Str("1/2".into()), gp)?;
    ensure!(le(&half, &bound, &mut w, gp)? && le(&bound, &Rational::one(), &mut w, gp)? =>
        KindOutOfScope, gp, "expected 1/2 <= command_bound <= 1");
    ensure!(!error.num().is_negative() => AliasPairCheckFailed, gp, "reading_error must be nonnegative");
    ensure!(le(&sample, &arrival, &mut w, gp)? => KindOutOfScope, gp, "packet cannot arrive before t=1");
    let merged = str_at(g_val, "observation_channel") == Some("merged");

    let wit = required_named(payload, "witness", "proof.payload.witness")?;
    let wp = "proof.payload.witness";
    let ga = scalar(wit, "gain_a", wp, &mut w)?;
    let gb = scalar(wit, "gain_b", wp, &mut w)?;
    let probe = scalar(wit, "probe", wp, &mut w)?;
    let shared = scalar(wit, "shared_reading", wp, &mut w)?;
    let reason = str_at(wit, "reason").unwrap_or("");
    ensure!(gains.contains(&ga) && gains.contains(&gb) => AliasPairCheckFailed, wp, "witness gains must belong to gain_support");
    let dg = w.sub(&gb, &ga, wp)?;
    ensure!(dg.num().is_positive() => AliasPairCheckFailed, wp, "witness requires strictly ordered gain_a < gain_b");

    let (lo_a, hi_a) = probe_interval_for_gain(&ga, &bound, &mut w, wp)?;
    let (lo_b, hi_b) = probe_interval_for_gain(&gb, &bound, &mut w, wp)?;
    let p_lo = max_r(&lo_a, &lo_b, &mut w, wp)?;
    let p_hi = min_r(&hi_a, &hi_b, &mut w, wp)?;
    let p_empty = !le(&p_lo, &p_hi, &mut w, wp)?;

    let two_eps = w.add(&error, &error, wp)?;
    let residual = match reason {
        "empty-probe-intersection" => {
            ensure!(p_empty => AliasPairCheckFailed, wp, "feasible probe intersection for (gain_a, gain_b) is non-empty");
            ensure!(probe == Rational::zero() && shared == Rational::zero() => AliasPairCheckFailed, wp, "empty-probe-intersection requires zero probe and shared_reading");
            Rational::zero()
        }
        "late-packet" => {
            ensure!(!le(&arrival, &Rational::one(), &mut w, wp)? => AliasPairCheckFailed, wp, "packet arrives on time (<= 1); late-packet exclusion invalid");
            ensure!(le(&bound.negate(), &probe, &mut w, wp)? && le(&probe, &bound, &mut w, wp)? => AliasPairCheckFailed, wp, "witness probe outside command_bound");
            if !p_empty {
                ensure!(le(&p_lo, &probe, &mut w, wp)? && le(&probe, &p_hi, &mut w, wp)? => AliasPairCheckFailed, wp, "witness probe outside joint probe interval");
            }
            let va = w.mul(&ga, &probe, wp)?;
            let vb = w.mul(&gb, &probe, wp)?;
            let vsum = w.add(&va, &vb, wp)?;
            let mid = w.mul(&vsum, &half, wp)?;
            ensure!(shared == mid => AliasPairCheckFailed, wp, "late-packet shared_reading must equal canonical midpoint");
            Rational::zero()
        }
        "merged-observations" => {
            ensure!(merged => AliasPairCheckFailed, wp, "merged-observations requires game.observation_channel == \"merged\"");
            ensure!(le(&bound.negate(), &probe, &mut w, wp)? && le(&probe, &bound, &mut w, wp)? => AliasPairCheckFailed, wp, "witness probe outside command_bound");
            if !p_empty {
                ensure!(le(&p_lo, &probe, &mut w, wp)? && le(&probe, &p_hi, &mut w, wp)? => AliasPairCheckFailed, wp, "witness probe outside joint probe interval");
            }
            let va = w.mul(&ga, &probe, wp)?;
            let vb = w.mul(&gb, &probe, wp)?;
            let vsum = w.add(&va, &vb, wp)?;
            let mid = w.mul(&vsum, &half, wp)?;
            ensure!(shared == mid => AliasPairCheckFailed, wp, "merged-observations shared_reading must equal canonical midpoint");
            Rational::zero()
        }
        "observation-overlap" => {
            ensure!(!p_empty => AliasPairCheckFailed, wp, "probe intersection is empty; use empty-probe-intersection");
            // Compute exact maximum |p| over the full game intersection `P_all <= P(ga, gb)`.
            let (mut all_lo, mut all_hi) = (p_lo, p_hi);
            for g in &gains {
                let (gl, gh) = probe_interval_for_gain(g, &bound, &mut w, wp)?;
                all_lo = max_r(&all_lo, &gl, &mut w, wp)?;
                all_hi = min_r(&all_hi, &gh, &mut w, wp)?;
            }
            ensure!(le(&all_lo, &all_hi, &mut w, wp)? => AliasPairCheckFailed, wp, "full-game probe intersection is empty");
            let max_p = max_r(&abs_r(&all_lo), &abs_r(&all_hi), &mut w, wp)?;
            let dg_p = w.mul(&dg, &max_p, wp)?;
            let res = w.sub(&dg_p, &two_eps, wp)?;
            ensure!(!res.num().is_positive() => AliasPairCheckFailed, wp, "gains are strictly separable; exclusion claim is false");
            ensure!(le(&all_lo, &probe, &mut w, wp)? && le(&probe, &all_hi, &mut w, wp)? && abs_r(&probe) == max_p =>
                AliasPairCheckFailed, wp, "witness probe must attain max |p| in the feasible probe interval");
            let va = w.mul(&ga, &probe, wp)?;
            let vb = w.mul(&gb, &probe, wp)?;
            let da = abs_r(&w.sub(&shared, &va, wp)?);
            let db = abs_r(&w.sub(&shared, &vb, wp)?);
            ensure!(le(&da, &error, &mut w, wp)? && le(&db, &error, &mut w, wp)? =>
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
