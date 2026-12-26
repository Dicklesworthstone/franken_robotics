//! Independent exact replay of the three-tick docking observation game.

use super::common::{
    MISSION_QUANTIFIERS, closed_all, ensure, err, is_fixed_singleton_cell,
    is_fixed_singleton_domain, rational_slash_json, rej, rejected, req_arr, required_named,
    same_canon, str_at,
};
use crate::json::{JsonValue, parse_canonical};
use crate::kinds::lp_farkas::ExactWork;
use crate::kinds::registry::{CheckOutcome, CheckVerdict, Checker};
use crate::kinds::rules::RuleId;
use crate::limits::{COMPILED_LIMITS, Limits};
use crate::rational::Rational;
use crate::schema::{Bundle, Domain, RuleRejection};

pub const PAYLOAD_SCHEMA: &str = "frob.cert.payload.finite-game/1";
pub const PROFILE: &str = "three-tick-docking";
pub const FRAME: &str = "docking rail 1D, +x toward dock";
pub const CHART: &str = "fixed three-tick docking design";
pub const COMMAND_BOUND_INTERVAL_CHART: &str = "three-tick docking command_bound interval";
pub const READING_ERROR_INTERVAL_CHART: &str = "three-tick docking reading_error interval";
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
pub const MAX_WORLDS: usize = 64;
pub const MAX_EXACT_WORK: usize = super::lp_farkas::MAX_EXACT_WORK;

const UNKNOWN_MSG: &str = "field is outside the three-tick docking profile";
pub(super) const GAME_KEYS: &[&str] = &[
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
const POLICY_KEYS: &[&str] = &[
    "probe",
    "threshold",
    "without_packet",
    "reading_le",
    "reading_gt",
];

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Replay {
    pub world: usize,
    pub gain: Rational,
    pub error: Rational,
    pub reading: Rational,
    pub commands: [Rational; 3],
    pub position: Rational,
    pub velocity: Rational,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GameReplay {
    pub worlds: usize,
    pub reachable_branches: usize,
    pub error_vertices: Vec<Replay>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum DockingDomain {
    Fixed,
    CommandBound {
        lo: Rational,
        hi: Rational,
        lo_closed: bool,
        hi_closed: bool,
    },
    ReadingError {
        lo: Rational,
        hi: Rational,
        lo_closed: bool,
        hi_closed: bool,
    },
}

impl DockingDomain {
    pub(super) fn interval_meta(&self) -> Option<(&'static str, &Rational, &Rational, bool, bool)> {
        match self {
            Self::Fixed => None,
            Self::CommandBound {
                lo,
                hi,
                lo_closed,
                hi_closed,
            } => Some(("command_bound", lo, hi, *lo_closed, *hi_closed)),
            Self::ReadingError {
                lo,
                hi,
                lo_closed,
                hi_closed,
            } => Some(("reading_error", lo, hi, *lo_closed, *hi_closed)),
        }
    }

    pub(super) fn validate_bounds_and_contains(
        &self,
        game: &DockingGame,
        work: &mut ExactWork,
        fail_rule: RuleId,
    ) -> Result<(), RuleRejection> {
        let (lo, hi, lo_closed, hi_closed, rep, path, msg) = match self {
            Self::Fixed => return Ok(()),
            Self::CommandBound {
                lo,
                hi,
                lo_closed,
                hi_closed,
            } => {
                ensure!(
                    le(&game.half, lo, work, "domain.cell.lo")?
                        && le(hi, &Rational::one(), work, "domain.cell.hi")?
                    => KindOutOfScope,
                    "domain.cell",
                    "the docking fixture requires 1/2 <= command_bound <= 1 across the interval"
                );
                (
                    lo,
                    hi,
                    *lo_closed,
                    *hi_closed,
                    &game.bound,
                    "proof.payload.game.command_bound",
                    "game.command_bound must lie inside the claimed command_bound interval",
                )
            }
            Self::ReadingError {
                lo,
                hi,
                lo_closed,
                hi_closed,
            } => {
                ensure!(
                    !lo.num().is_negative() => KindOutOfScope,
                    "domain.cell.lo",
                    "reading_error interval lower bound must be nonnegative"
                );
                (
                    lo,
                    hi,
                    *lo_closed,
                    *hi_closed,
                    &game.error,
                    "proof.payload.game.reading_error",
                    "game.reading_error must lie inside the claimed reading_error interval",
                )
            }
        };
        let width = work.sub(hi, lo, "domain.cell")?;
        ensure!(
            !(width.is_negative() || (width.is_zero() && !(lo_closed && hi_closed))) => KindOutOfScope,
            "domain.cell",
            "docking domain interval is reversed or empty"
        );
        let d_lo = work.sub(rep, lo, path)?;
        let ok_lo = d_lo.is_positive() || (lo_closed && d_lo.is_zero());
        let d_hi = work.sub(hi, rep, path)?;
        let ok_hi = d_hi.is_positive() || (hi_closed && d_hi.is_zero());
        if !(ok_lo && ok_hi) {
            return err(fail_rule, path, msg);
        }
        Ok(())
    }
}

struct IntervalReplayMeta {
    parameter: &'static str,
    lo: Rational,
    hi: Rational,
    lo_closed: bool,
    hi_closed: bool,
    max_policy_command: Rational,
    uniform_separation_margin_inf: Option<Rational>,
}

impl GameReplay {
    fn vertices_json(&self) -> JsonValue {
        let vertices = self.error_vertices.iter().map(|r| {
            JsonValue::Obj(vec![
                (
                    "commands".into(),
                    JsonValue::Arr(r.commands.iter().map(rational_slash_json).collect()),
                ),
                ("error".into(), rational_slash_json(&r.error)),
                ("gain".into(), rational_slash_json(&r.gain)),
                ("position".into(), rational_slash_json(&r.position)),
                ("reading".into(), rational_slash_json(&r.reading)),
                ("velocity".into(), rational_slash_json(&r.velocity)),
                ("world".into(), JsonValue::Int(r.world as i64)),
            ])
        });
        JsonValue::Arr(vertices.collect())
    }

    pub fn into_json(self) -> JsonValue {
        JsonValue::Obj(vec![
            ("error_vertices".into(), self.vertices_json()),
            (
                "reachable_branches".into(),
                JsonValue::Int(self.reachable_branches as i64),
            ),
            ("worlds".into(), JsonValue::Int(self.worlds as i64)),
        ])
    }

    fn into_json_with_meta(self, meta: Option<IntervalReplayMeta>) -> JsonValue {
        let Some(meta) = meta else {
            return self.into_json();
        };
        JsonValue::Obj(vec![
            (
                "domain_closed".into(),
                JsonValue::Arr(vec![
                    JsonValue::Bool(meta.lo_closed),
                    JsonValue::Bool(meta.hi_closed),
                ]),
            ),
            ("domain_hi".into(), rational_slash_json(&meta.hi)),
            ("domain_lo".into(), rational_slash_json(&meta.lo)),
            (
                "domain_parameter".into(),
                JsonValue::Str(meta.parameter.into()),
            ),
            ("error_vertices".into(), self.vertices_json()),
            (
                "max_policy_command".into(),
                rational_slash_json(&meta.max_policy_command),
            ),
            (
                "reachable_branches".into(),
                JsonValue::Int(self.reachable_branches as i64),
            ),
            (
                "uniform_separation_margin_inf".into(),
                meta.uniform_separation_margin_inf
                    .as_ref()
                    .map_or(JsonValue::Null, rational_slash_json),
            ),
            ("worlds".into(), JsonValue::Int(self.worlds as i64)),
        ])
    }
}

pub(crate) struct FiniteGameChecker;
pub(crate) static CHECKER: FiniteGameChecker = FiniteGameChecker;

impl Checker for FiniteGameChecker {
    fn kind(&self) -> &'static str {
        "finite-game"
    }
    fn version(&self) -> u32 {
        1
    }

    fn check(&self, payload: &JsonValue) -> CheckVerdict {
        match recompute_game(payload, &COMPILED_LIMITS) {
            Ok(_) => CheckVerdict::Accept,
            Err(e) => rejected(e).verdict,
        }
    }

    fn check_bundle(&self, bundle: &Bundle, limits: &Limits) -> CheckOutcome {
        match bind_statement(bundle, limits)
            .and_then(|domain| recompute_game_on_domain(&bundle.proof.payload, &domain, limits))
        {
            Ok((replay, meta)) => CheckOutcome {
                verdict: CheckVerdict::Accept,
                path: "proof.payload".into(),
                recomputed_values: Some(replay.into_json_with_meta(meta)),
            },
            Err(e) => rejected(e),
        }
    }
}

fn closed(value: &JsonValue, keys: &[&str], path: &str) -> Result<(), RuleRejection> {
    closed_all(value, keys, path, UNKNOWN_MSG)
}

pub(super) fn check_docking_shape(
    payload: &JsonValue,
    expected_schema: &str,
    third_key: &str,
    third_keys: &[&str],
    allow_obs_channel: bool,
    unknown_msg: &str,
) -> Result<(), RuleRejection> {
    closed_all(
        payload,
        &["schema", "profile", "game", third_key],
        "proof.payload",
        unknown_msg,
    )?;
    ensure!(str_at(payload, "schema") == Some(expected_schema) => SchemaUnknown,
        "proof.payload.schema", "unexpected docking payload schema");
    ensure!(str_at(payload, "profile") == Some(PROFILE) => KindOutOfScope,
        "proof.payload.profile", "only three-tick docking is supported");
    let game = required_named(payload, "game", "proof.payload.game")?;
    if allow_obs_channel {
        let entries = game.as_obj().ok_or_else(|| {
            rej(
                RuleId::SchemaFieldType,
                "proof.payload.game",
                "expected an object",
            )
        })?;
        for (i, (key, _)) in entries.iter().enumerate() {
            ensure!(GAME_KEYS.contains(&key.as_str()) || key == "observation_channel" =>
                SchemaUnknownField, format!("proof.payload.game.{key}"), unknown_msg);
            ensure!(!entries[..i].iter().any(|(prev, _)| prev == key) =>
                JsonDuplicateKey, "proof.payload.game", "duplicate field");
        }
        for key in GAME_KEYS {
            required_named(game, key, &format!("proof.payload.game.{key}"))?;
        }
        if let Some(ch) = game.get("observation_channel") {
            ensure!(ch.as_str() == Some("merged") => KindOutOfScope,
                "proof.payload.game.observation_channel", "observation_channel may only be \"merged\"");
        }
    } else {
        closed_all(game, GAME_KEYS, "proof.payload.game", unknown_msg)?;
    }
    ensure!(str_at(game, "gain_persistence") == Some("fixed-per-execution")
        && str_at(game, "terminal_comparator") == Some("==") =>
        KindOutOfScope, "proof.payload.game", "persistent gain and exact terminal equalities required");
    let third_path = format!("proof.payload.{third_key}");
    closed_all(
        required_named(payload, third_key, &third_path)?,
        third_keys,
        &third_path,
        unknown_msg,
    )
}

fn payload_shape(payload: &JsonValue) -> Result<(), RuleRejection> {
    check_docking_shape(
        payload,
        PAYLOAD_SCHEMA,
        "policy",
        POLICY_KEYS,
        false,
        UNKNOWN_MSG,
    )
}

fn pair_matches(value: &JsonValue, number: &Rational) -> bool {
    let (n, d) = number.to_pair_strings();
    value.as_arr().is_some_and(|p| {
        p.len() == 2 && p[0].as_str() == Some(n.as_str()) && p[1].as_str() == Some(d.as_str())
    })
}

pub(crate) fn validate_raw_domain(domain: &JsonValue, path: &str) -> Result<(), RuleRejection> {
    closed(domain, &["chart", "cell"], path)?;
    let cell_path = format!("{path}.cell");
    let cell = required_named(domain, "cell", path)?;
    closed(cell, &["lo", "hi", "closed"], &cell_path)?;
    match str_at(domain, "chart") {
        Some(CHART) => {
            ensure!(is_fixed_singleton_cell(cell) => KindOutOfScope, path,
                "this profile proves one fixed docking design, encoded by the closed singleton [0,0]");
            Ok(())
        }
        Some(COMMAND_BOUND_INTERVAL_CHART | READING_ERROR_INTERVAL_CHART) => {
            for key in ["lo", "hi"] {
                let ep = format!("{cell_path}.{key}");
                let pair = req_arr(required_named(cell, key, &ep)?, &ep)?;
                ensure!(pair.len() == 2 && pair.iter().all(|v| v.as_str().is_some()) => KindOutOfScope,
                    &ep, "expected one canonical rational pair [numerator, denominator]");
            }
            let cl_path = format!("{cell_path}.closed");
            let cl = req_arr(required_named(cell, "closed", &cl_path)?, &cl_path)?;
            ensure!(cl.len() == 2 && cl.iter().all(|v| v.as_bool().is_some()) => KindOutOfScope,
                &cl_path, "expected [lower_closed, upper_closed] booleans");
            Ok(())
        }
        _ => err(
            RuleId::KindOutOfScope,
            path,
            "unsupported docking domain chart",
        ),
    }
}

fn bind_domain(
    bundle_domain: &Domain,
    raw_query_domain: &JsonValue,
) -> Result<DockingDomain, RuleRejection> {
    validate_raw_domain(raw_query_domain, "query.domain")?;
    let cell = required_named(raw_query_domain, "cell", "query.domain.cell")?;
    let cl = req_arr(
        required_named(cell, "closed", "query.domain.cell.closed")?,
        "query.domain.cell.closed",
    )?;
    let q_closed = (
        cl[0].as_bool().unwrap_or(false),
        cl[1].as_bool().unwrap_or(false),
    );
    ensure!(
        str_at(raw_query_domain, "chart") == Some(bundle_domain.chart.as_str())
            && bundle_domain.cell.lo.len() == 1
            && bundle_domain.cell.hi.len() == 1
            && pair_matches(
                required_named(cell, "lo", "query.domain.cell.lo")?,
                &bundle_domain.cell.lo[0],
            )
            && pair_matches(
                required_named(cell, "hi", "query.domain.cell.hi")?,
                &bundle_domain.cell.hi[0],
            )
            && bundle_domain.cell.closed.as_deref() == Some(&[q_closed])
        => QueryDomain, "domain",
        "bundle and query must have the exact same docking domain chart, endpoints and closure"
    );
    let lo = bundle_domain.cell.lo[0].clone();
    let hi = bundle_domain.cell.hi[0].clone();
    let (lo_closed, hi_closed) = q_closed;
    match bundle_domain.chart.as_str() {
        CHART => {
            ensure!(is_fixed_singleton_domain(bundle_domain, CHART) => QueryDomain, "domain",
                "bundle and query must have the same fixed docking domain");
            Ok(DockingDomain::Fixed)
        }
        COMMAND_BOUND_INTERVAL_CHART => {
            ensure!(lo < hi || (lo_closed && hi_closed) => KindOutOfScope, "domain.cell",
                "docking command_bound interval is reversed or empty");
            Ok(DockingDomain::CommandBound {
                lo,
                hi,
                lo_closed,
                hi_closed,
            })
        }
        READING_ERROR_INTERVAL_CHART => {
            ensure!(lo < hi || (lo_closed && hi_closed) => KindOutOfScope, "domain.cell",
                "docking reading_error interval is reversed or empty");
            Ok(DockingDomain::ReadingError {
                lo,
                hi,
                lo_closed,
                hi_closed,
            })
        }
        _ => err(
            RuleId::KindOutOfScope,
            "domain",
            "unsupported docking domain chart",
        ),
    }
}

pub(super) fn bind_docking_statement(
    bundle: &Bundle,
    limits: &Limits,
    claim_kind: &str,
    unknown_msg: &str,
) -> Result<DockingDomain, RuleRejection> {
    ensure!(
        bundle.claim.kind == claim_kind
            && bundle.claim.horizon == HORIZON
            && bundle.claim.quantifiers.iter().map(String::as_str).eq(QUANTIFIERS.iter().copied())
            && bundle.claim.cost_bounds.is_none()
            && bundle.claim.unresolved_mass.is_none()
            && bundle.assumptions.is_empty()
            && bundle.lineage.alpha_spend.is_empty()
        => KindOutOfScope, "claim",
        "only the explicit three-tick docking claim under the exact causal mission prefix is established"
    );
    ensure!(
        bundle.proof.side_conditions.is_empty()
            && bundle.proof.required_side_conditions.is_empty()
            && bundle.proof.primitive_equations.iter().map(String::as_str).eq(PRIMITIVE_EQUATIONS.iter().copied())
            && bundle.proof.equations_dag.is_none()
        => SideConditionRejected, "proof.primitive_equations",
        "only the declared three-tick dynamics, reading, command bound and terminal equalities are checked"
    );
    ensure!(
        bundle.definitions.units == "SI"
            && bundle.definitions.frame == FRAME
            && bundle.definitions.clocks.iter().map(JsonValue::as_str).eq(CLOCKS.iter().copied().map(Some))
            && bundle.definitions.ports_ordered.iter().map(String::as_str).eq(PORTS.iter().copied())
        => FieldType, "definitions", "the docking profile fixes its SI frame, one clock, and one actuator port"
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
        unknown_msg,
    )?;
    ensure!(
        str_at(&query, "schema") == Some("frob.mission.query/1")
            && str_at(&query, "model") == Some(bundle.plant.model.as_str())
            && req_arr(required_named(&query, "assumptions", "query.assumptions")?, "query.assumptions")?.is_empty()
            && req_arr(required_named(&query, "quantifiers", "query.quantifiers")?, "query.quantifiers")?
                .iter().map(JsonValue::as_str).eq(QUANTIFIERS.iter().copied().map(Some))
        => QueryMismatch, "query.bytes",
        "the complete model, mission prefix and empty assumptions must match the docking statement"
    );
    let statement = required_named(&query, "statement", "query.statement")?;
    closed_all(
        statement,
        &["schema", "profile", "game"],
        "query.statement",
        unknown_msg,
    )?;
    for key in ["schema", "profile", "game"] {
        ensure!(same_canon(required_named(statement, key, "query.statement")?, required_named(&bundle.proof.payload, key, "proof.payload")?) =>
            QueryMismatch, format!("proof.payload.{key}"),
            "the entire game must equal the query, including all worlds, timing and exact terminal predicates");
    }
    let pc = required_named(&query, "policy_class", "query.policy_class")?;
    closed_all(
        pc,
        &["kind", "indexing", "decision_makers", "randomization"],
        "query.policy_class",
        unknown_msg,
    )?;
    ensure!(
        str_at(pc, "kind") == Some("causal")
            && str_at(pc, "indexing") == Some("nominal-design")
            && pc.get("decision_makers").and_then(JsonValue::as_i64) == Some(1)
            && str_at(pc, "randomization") == Some("none")
        => KindOutOfScope, "query.policy_class",
        "the profile requires one deterministic causal decision maker indexed by the known nominal design"
    );
    bind_domain(
        &bundle.domain,
        required_named(&query, "domain", "query.domain")?,
    )
}

fn bind_statement(bundle: &Bundle, limits: &Limits) -> Result<DockingDomain, RuleRejection> {
    payload_shape(&bundle.proof.payload)?;
    bind_docking_statement(bundle, limits, "family-inclusion", UNKNOWN_MSG)
}

pub(super) struct DockingGame {
    pub(super) gains: Vec<Rational>,
    pub(super) bound: Rational,
    pub(super) error: Rational,
    pub(super) arrival: Rational,
    pub(super) arrived: [bool; 2],
    pub(super) half: Rational,
}

struct Policy {
    probe: Rational,
    threshold: Rational,
    without_packet: [Rational; 2],
    reading_le: [Rational; 2],
    reading_gt: [Rational; 2],
}

pub(super) fn scalar(
    v: &JsonValue,
    key: &str,
    path: &str,
    work: &mut ExactWork,
) -> Result<Rational, RuleRejection> {
    let p = format!("{path}.{key}");
    work.parse(required_named(v, key, &p)?, &p)
}

pub(super) fn le(
    a: &Rational,
    b: &Rational,
    work: &mut ExactWork,
    path: &str,
) -> Result<bool, RuleRejection> {
    Ok(!work.sub(a, b, path)?.num().is_positive())
}

pub(super) fn parse_docking_game(
    value: &JsonValue,
    work: &mut ExactWork,
    fail_rule: RuleId,
) -> Result<DockingGame, RuleRejection> {
    let path = "proof.payload.game";
    let support = req_arr(required_named(value, "gain_support", path)?, path)?;
    let mut gains = Vec::with_capacity(support.len());
    for (i, g) in support.iter().enumerate() {
        let g = work.parse(g, &format!("{path}.gain_support[{i}]"))?;
        if !g.num().is_positive() || gains.iter().any(|prev| prev == &g) {
            return err(
                fail_rule,
                path,
                "gain support must contain unique positive gains",
            );
        }
        gains.push(g);
    }
    let bound = scalar(value, "command_bound", path, work)?;
    let error = scalar(value, "reading_error", path, work)?;
    let sample = scalar(value, "packet_sample_time", path, work)?;
    let arrival = scalar(value, "packet_arrival_time", path, work)?;
    ensure!(
        sample == Rational::one()
            && scalar(value, "initial_position", path, work)? == Rational::zero()
            && scalar(value, "initial_velocity", path, work)? == Rational::zero()
            && scalar(value, "terminal_position", path, work)? == Rational::one()
            && scalar(value, "terminal_velocity", path, work)? == Rational::zero()
        => KindOutOfScope, path, "the profile fixes sampling at t=1, initial (0,0), and terminal (1,0)"
    );
    let half = work.parse(&JsonValue::Str("1/2".into()), path)?;
    ensure!(le(&half, &bound, work, path)? && le(&bound, &Rational::one(), work, path)? =>
        KindOutOfScope, path, "the docking fixture requires 1/2 <= command_bound <= 1");
    if error.num().is_negative() {
        return err(fail_rule, path, "reading error radius must be nonnegative");
    }
    ensure!(le(&sample, &arrival, work, path)? => KindOutOfScope, path, "the packet cannot arrive before it is sampled");
    let arrived = [
        le(&arrival, &Rational::one(), work, path)?,
        le(&arrival, &Rational::from_i64(2), work, path)?,
    ];
    Ok(DockingGame {
        gains,
        bound,
        error,
        arrival,
        arrived,
        half,
    })
}

fn command_pair(
    v: &JsonValue,
    key: &str,
    work: &mut ExactWork,
) -> Result<[Rational; 2], RuleRejection> {
    let p = format!("proof.payload.policy.{key}");
    let pair = req_arr(required_named(v, key, &p)?, &p)?;
    ensure!(pair.len() == 2 => FiniteGameCheckFailed, &p, "one command is required for each of decisions 1 and 2");
    Ok([
        work.parse(&pair[0], &format!("{p}[0]"))?,
        work.parse(&pair[1], &format!("{p}[1]"))?,
    ])
}

fn check_cmd(
    cmd: &Rational,
    bound: &Rational,
    work: &mut ExactWork,
    path: &str,
) -> Result<(), RuleRejection> {
    ensure!(le(&bound.negate(), cmd, work, path)? && le(cmd, bound, work, path)? =>
        FiniteGameCheckFailed, path, "a candidate command exceeds the exact actuator bound");
    Ok(())
}

fn parse_policy(
    value: &JsonValue,
    effective_bound: &Rational,
    work: &mut ExactWork,
) -> Result<(Policy, Rational), RuleRejection> {
    let path = "proof.payload.policy";
    let policy = Policy {
        probe: scalar(value, "probe", path, work)?,
        threshold: scalar(value, "threshold", path, work)?,
        without_packet: command_pair(value, "without_packet", work)?,
        reading_le: command_pair(value, "reading_le", work)?,
        reading_gt: command_pair(value, "reading_gt", work)?,
    };
    check_cmd(
        &policy.probe,
        effective_bound,
        work,
        "proof.payload.policy.probe",
    )?;
    let mut max_cmd = policy.probe.abs();
    for (name, pair) in [
        ("without_packet", &policy.without_packet),
        ("reading_le", &policy.reading_le),
        ("reading_gt", &policy.reading_gt),
    ] {
        for (i, c) in pair.iter().enumerate() {
            let p = format!("{path}.{name}[{i}]");
            check_cmd(c, effective_bound, work, &p)?;
            let mag = c.abs();
            if !le(&mag, &max_cmd, work, &p)? {
                max_cmd = mag;
            }
        }
    }
    Ok((policy, max_cmd))
}

fn commands(game: &DockingGame, policy: &Policy, lower: bool) -> [Rational; 3] {
    let obs = if lower {
        &policy.reading_le
    } else {
        &policy.reading_gt
    };
    [
        policy.probe.clone(),
        if game.arrived[0] {
            &obs[0]
        } else {
            &policy.without_packet[0]
        }
        .clone(),
        if game.arrived[1] {
            &obs[1]
        } else {
            &policy.without_packet[1]
        }
        .clone(),
    ]
}

fn replay(
    gain: &Rational,
    cmds: &[Rational; 3],
    work: &mut ExactWork,
    path: &str,
) -> Result<(Rational, Rational), RuleRejection> {
    let half = work.parse(&JsonValue::Str("1/2".into()), path)?;
    let (mut pos, mut vel) = (Rational::zero(), Rational::zero());
    for cmd in cmds {
        let acc = work.mul(gain, cmd, path)?;
        let half_acc = work.mul(&acc, &half, path)?;
        let disp = work.add(&vel, &half_acc, path)?;
        pos = work.add(&pos, &disp, path)?;
        vel = work.add(&vel, &acc, path)?;
    }
    ensure!(pos == Rational::one() && vel == Rational::zero() => FiniteGameCheckFailed, path,
        format!("reachable execution ends at ({}, {}), required (1, 0)", pos.to_slash_string(), vel.to_slash_string()));
    Ok((pos, vel))
}

fn compute_uniform_margin_inf(
    gains: &[Rational],
    probe: &Rational,
    max_error: &Rational,
    work: &mut ExactWork,
) -> Result<Option<Rational>, RuleRejection> {
    if gains.len() < 2 {
        return Ok(None);
    }
    let mut sorted = gains.to_vec();
    for i in 1..sorted.len() {
        let mut j = i;
        while j > 0
            && !le(
                &sorted[j - 1],
                &sorted[j],
                work,
                "proof.payload.game.gain_support",
            )?
        {
            sorted.swap(j - 1, j);
            j -= 1;
        }
    }
    let abs_p = probe.abs();
    let two_err = work.add(max_error, max_error, "proof.payload.policy.probe")?;
    let mut min_gap: Option<Rational> = None;
    for pair in sorted.windows(2) {
        let dg = work.sub(&pair[1], &pair[0], "proof.payload.game.gain_support")?;
        let sep = work.mul(&dg, &abs_p, "proof.payload.policy.probe")?;
        let gap = work.sub(&sep, &two_err, "proof.payload.policy.probe")?;
        min_gap = match min_gap {
            None => Some(gap),
            Some(cur) if !le(&cur, &gap, work, "proof.payload.policy.probe")? => Some(gap),
            Some(cur) => Some(cur),
        };
    }
    Ok(min_gap)
}

fn recompute_game_on_domain(
    payload: &JsonValue,
    domain: &DockingDomain,
    limits: &Limits,
) -> Result<(GameReplay, Option<IntervalReplayMeta>), RuleRejection> {
    payload_shape(payload)?;
    let raw_game = required_named(payload, "game", "proof.payload.game")?;
    let gains = req_arr(
        required_named(raw_game, "gain_support", "proof.payload.game.gain_support")?,
        "proof.payload.game.gain_support",
    )?;
    ensure!(!gains.is_empty() => FiniteGameCheckFailed, "proof.payload.game.gain_support", "the admitted world set cannot be empty");
    ensure!(gains.len() <= MAX_WORLDS => LimitsExceeded, "proof.payload.game.gain_support", "the docking profile admits at most 64 worlds");
    let extra_entries = usize::from(!matches!(domain, DockingDomain::Fixed)) * 2;
    ensure!(2 * (gains.len() + 16) + extra_entries <= limits.max_numeric_entries.min(COMPILED_LIMITS.max_numeric_entries) =>
        LimitsExceeded, "proof.payload", "docking payload exceeds the numeric-entry limit");
    let mut work = ExactWork::new(limits);
    let game = parse_docking_game(raw_game, &mut work, RuleId::FiniteGameCheckFailed)?;
    domain.validate_bounds_and_contains(&game, &mut work, RuleId::FiniteGameCheckFailed)?;

    // For a command_bound interval `<lo, hi>` (even with `!lo_closed`), a constant policy
    // satisfies `|u_k| <= U` for every `U` in the interval iff `|u_k| <= lo`.
    let effective_bound = match domain {
        DockingDomain::CommandBound { lo, .. } => lo,
        DockingDomain::Fixed | DockingDomain::ReadingError { .. } => &game.bound,
    };
    let (policy, max_policy_command) = parse_policy(
        required_named(payload, "policy", "proof.payload.policy")?,
        effective_bound,
        &mut work,
    )?;

    // For a reading_error interval `<lo, hi>`, the union of `[-eps, +eps]` over `eps` in the
    // interval is closed `[-hi, +hi]` when `hi_closed`, and open `(-hi, +hi)` when `!hi_closed`.
    let (effective_error, error_open_upper) = match domain {
        DockingDomain::ReadingError { hi, hi_closed, .. } => (hi, !*hi_closed),
        DockingDomain::Fixed | DockingDomain::CommandBound { .. } => (&game.error, false),
    };

    let (mut error_vertices, mut reachable_branches) =
        (Vec::with_capacity(2 * game.gains.len()), 0);
    for (world, gain) in game.gains.iter().enumerate() {
        let path = format!("proof.payload.game.gain_support[{world}]");
        let true_r = work.mul(gain, &policy.probe, &path)?;
        let lo_r = work.sub(&true_r, effective_error, &path)?;
        let hi_r = work.add(&true_r, effective_error, &path)?;
        let le_reachable = if error_open_upper {
            work.sub(&policy.threshold, &lo_r, &path)?.is_positive()
        } else {
            le(&lo_r, &policy.threshold, &mut work, &path)?
        };
        let gt_reachable = !le(&hi_r, &policy.threshold, &mut work, &path)?;
        for (lower, reachable) in [(true, le_reachable), (false, gt_reachable)] {
            if reachable {
                replay(gain, &commands(&game, &policy, lower), &mut work, &path)?;
                reachable_branches += 1;
            }
        }
        for error in [game.error.negate(), game.error.clone()] {
            let reading = work.add(&true_r, &error, &path)?;
            let cmds = commands(
                &game,
                &policy,
                le(&reading, &policy.threshold, &mut work, &path)?,
            );
            let (position, velocity) = replay(gain, &cmds, &mut work, &path)?;
            error_vertices.push(Replay {
                world,
                gain: gain.clone(),
                error,
                reading,
                commands: cmds,
                position,
                velocity,
            });
        }
    }
    let meta = match domain.interval_meta() {
        None => None,
        Some((parameter, lo, hi, lo_closed, hi_closed)) => Some(IntervalReplayMeta {
            parameter,
            lo: lo.clone(),
            hi: hi.clone(),
            lo_closed,
            hi_closed,
            max_policy_command,
            uniform_separation_margin_inf: compute_uniform_margin_inf(
                &game.gains,
                &policy.probe,
                effective_error,
                &mut work,
            )?,
        }),
    };
    Ok((
        GameReplay {
            worlds: game.gains.len(),
            reachable_branches,
            error_vertices,
        },
        meta,
    ))
}

pub fn recompute_game(payload: &JsonValue, limits: &Limits) -> Result<GameReplay, RuleRejection> {
    recompute_game_on_domain(payload, &DockingDomain::Fixed, limits).map(|(replay, _)| replay)
}
