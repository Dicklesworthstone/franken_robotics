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
use crate::schema::{Bundle, RuleRejection};

pub const PAYLOAD_SCHEMA: &str = "frob.cert.payload.finite-game/1";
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

impl GameReplay {
    pub fn into_json(self) -> JsonValue {
        let vertices = self.error_vertices.into_iter().map(|r| {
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
        JsonValue::Obj(vec![
            ("error_vertices".into(), JsonValue::Arr(vertices.collect())),
            (
                "reachable_branches".into(),
                JsonValue::Int(self.reachable_branches as i64),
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
            .and_then(|()| recompute_game(&bundle.proof.payload, limits))
        {
            Ok(replay) => CheckOutcome {
                verdict: CheckVerdict::Accept,
                path: "proof.payload".into(),
                recomputed_values: Some(replay.into_json()),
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

pub(crate) fn validate_raw_domain(domain: &JsonValue, path: &str) -> Result<(), RuleRejection> {
    closed(domain, &["chart", "cell"], path)?;
    let cell = required_named(domain, "cell", path)?;
    closed(cell, &["lo", "hi", "closed"], &format!("{path}.cell"))?;
    ensure!(str_at(domain, "chart") == Some(CHART) && is_fixed_singleton_cell(cell) =>
        KindOutOfScope, path, "this profile proves one fixed docking design, encoded by the closed singleton [0,0]");
    Ok(())
}

pub(super) fn bind_docking_statement(
    bundle: &Bundle,
    limits: &Limits,
    claim_kind: &str,
    unknown_msg: &str,
) -> Result<(), RuleRejection> {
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
    validate_raw_domain(
        required_named(&query, "domain", "query.domain")?,
        "query.domain",
    )?;
    ensure!(is_fixed_singleton_domain(&bundle.domain, CHART) => QueryDomain, "domain",
        "bundle and query must have the same fixed docking domain");
    Ok(())
}

fn bind_statement(bundle: &Bundle, limits: &Limits) -> Result<(), RuleRejection> {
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
    game: &DockingGame,
    work: &mut ExactWork,
) -> Result<Policy, RuleRejection> {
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
        &game.bound,
        work,
        "proof.payload.policy.probe",
    )?;
    for (name, pair) in [
        ("without_packet", &policy.without_packet),
        ("reading_le", &policy.reading_le),
        ("reading_gt", &policy.reading_gt),
    ] {
        for (i, c) in pair.iter().enumerate() {
            check_cmd(c, &game.bound, work, &format!("{path}.{name}[{i}]"))?;
        }
    }
    Ok(policy)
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

pub fn recompute_game(payload: &JsonValue, limits: &Limits) -> Result<GameReplay, RuleRejection> {
    payload_shape(payload)?;
    let raw_game = required_named(payload, "game", "proof.payload.game")?;
    let gains = req_arr(
        required_named(raw_game, "gain_support", "proof.payload.game.gain_support")?,
        "proof.payload.game.gain_support",
    )?;
    ensure!(!gains.is_empty() => FiniteGameCheckFailed, "proof.payload.game.gain_support", "the admitted world set cannot be empty");
    ensure!(gains.len() <= MAX_WORLDS => LimitsExceeded, "proof.payload.game.gain_support", "the docking profile admits at most 64 worlds");
    ensure!(2 * (gains.len() + 16) <= limits.max_numeric_entries.min(COMPILED_LIMITS.max_numeric_entries) =>
        LimitsExceeded, "proof.payload", "docking payload exceeds the numeric-entry limit");
    let mut work = ExactWork::new(limits);
    let game = parse_docking_game(raw_game, &mut work, RuleId::FiniteGameCheckFailed)?;
    let policy = parse_policy(
        required_named(payload, "policy", "proof.payload.policy")?,
        &game,
        &mut work,
    )?;
    let (mut error_vertices, mut reachable_branches) =
        (Vec::with_capacity(2 * game.gains.len()), 0);
    for (world, gain) in game.gains.iter().enumerate() {
        let path = format!("proof.payload.game.gain_support[{world}]");
        let true_r = work.mul(gain, &policy.probe, &path)?;
        let lo_r = work.sub(&true_r, &game.error, &path)?;
        let hi_r = work.add(&true_r, &game.error, &path)?;
        for (lower, reachable) in [
            (true, le(&lo_r, &policy.threshold, &mut work, &path)?),
            (false, !le(&hi_r, &policy.threshold, &mut work, &path)?),
        ] {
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
    Ok(GameReplay {
        worlds: game.gains.len(),
        reachable_branches,
        error_vertices,
    })
}
