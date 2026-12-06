//! Independent exact replay of the three-tick docking observation game.
//!
//! One common first command precedes the only informative packet. Later commands
//! use either the empty history or one of two disjoint reading sets. Checking
//! every reachable reading branch covers the entire closed error interval;
//! independently replayed error vertices are reported as additional evidence.
//! This profile establishes a supplied inclusion witness, never an exclusion.

use crate::json::{JsonValue, parse_canonical, serialize_canonical};
use crate::kinds::lp_farkas::{ExactWork, rational_json};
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
pub const QUANTIFIERS: &[&str] = &[
    "exists_causal_policy_per_design",
    "forall_admitted_worlds",
    "forall_admitted_executions",
];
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

const GAME_KEYS: &[&str] = &[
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

/// Independently recomputed terminal state at one error endpoint of one world.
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

/// Complete continuous-error verification, with exact endpoint replay reports.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GameReplay {
    pub worlds: usize,
    pub reachable_branches: usize,
    pub error_vertices: Vec<Replay>,
}

impl GameReplay {
    pub fn into_json(self) -> JsonValue {
        let vertices = self.error_vertices.into_iter().map(|replay| {
            JsonValue::Obj(vec![
                (
                    "commands".into(),
                    JsonValue::Arr(replay.commands.iter().map(rational_json).collect()),
                ),
                ("error".into(), rational_json(&replay.error)),
                ("gain".into(), rational_json(&replay.gain)),
                ("position".into(), rational_json(&replay.position)),
                ("reading".into(), rational_json(&replay.reading)),
                ("velocity".into(), rational_json(&replay.velocity)),
                ("world".into(), JsonValue::Int(replay.world as i64)),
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
            Err(error) => rejected(error).verdict,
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
            Err(error) => rejected(error),
        }
    }
}

fn rejected(error: RuleRejection) -> CheckOutcome {
    CheckOutcome {
        verdict: CheckVerdict::Reject {
            rule: error.rule,
            refusal: error.refusal,
            repairs: &[],
            message: error.message,
        },
        path: error.path,
        recomputed_values: None,
    }
}

fn fail(path: &str, message: impl Into<String>) -> RuleRejection {
    RuleRejection::new(RuleId::FiniteGameCheckFailed, path, message)
}

fn scope(path: &str, message: impl Into<String>) -> RuleRejection {
    RuleRejection::new(RuleId::KindOutOfScope, path, message)
}

fn required<'a>(
    value: &'a JsonValue,
    key: &str,
    path: &str,
) -> Result<&'a JsonValue, RuleRejection> {
    value.get(key).ok_or_else(|| {
        RuleRejection::new(RuleId::SchemaMissingField, path, format!("missing {key}"))
    })
}

fn array<'a>(value: &'a JsonValue, path: &str) -> Result<&'a [JsonValue], RuleRejection> {
    value
        .as_arr()
        .ok_or_else(|| RuleRejection::new(RuleId::SchemaFieldType, path, "expected an array"))
}

fn closed(value: &JsonValue, keys: &[&str], path: &str) -> Result<(), RuleRejection> {
    let entries = value
        .as_obj()
        .ok_or_else(|| RuleRejection::new(RuleId::SchemaFieldType, path, "expected an object"))?;
    for (index, (key, _)) in entries.iter().enumerate() {
        if !keys.contains(&key.as_str()) {
            return Err(RuleRejection::new(
                RuleId::SchemaUnknownField,
                format!("{path}.{key}"),
                "field is outside the three-tick docking profile",
            ));
        }
        if entries[..index].iter().any(|(previous, _)| previous == key) {
            return Err(RuleRejection::new(
                RuleId::JsonDuplicateKey,
                path,
                "duplicate field",
            ));
        }
    }
    for key in keys {
        required(value, key, &format!("{path}.{key}"))?;
    }
    Ok(())
}

fn same(actual: &JsonValue, expected: &JsonValue) -> bool {
    serialize_canonical(actual) == serialize_canonical(expected)
}

fn payload_shape(payload: &JsonValue) -> Result<(), RuleRejection> {
    closed(
        payload,
        &["schema", "profile", "game", "policy"],
        "proof.payload",
    )?;
    if payload.get("schema").and_then(JsonValue::as_str) != Some(PAYLOAD_SCHEMA) {
        return Err(RuleRejection::new(
            RuleId::SchemaUnknown,
            "proof.payload.schema",
            "expected the finite-game payload schema",
        ));
    }
    if payload.get("profile").and_then(JsonValue::as_str) != Some(PROFILE) {
        return Err(scope(
            "proof.payload.profile",
            "only three-tick docking is supported",
        ));
    }
    let game = required(payload, "game", "proof.payload.game")?;
    closed(game, GAME_KEYS, "proof.payload.game")?;
    if game.get("gain_persistence").and_then(JsonValue::as_str) != Some("fixed-per-execution")
        || game.get("terminal_comparator").and_then(JsonValue::as_str) != Some("==")
    {
        return Err(scope(
            "proof.payload.game",
            "the profile requires a persistent gain and exact terminal equalities",
        ));
    }
    closed(
        required(payload, "policy", "proof.payload.policy")?,
        POLICY_KEYS,
        "proof.payload.policy",
    )
}

/// Recognize the fixed-domain marker without parsing untrusted numbers.
pub(crate) fn validate_raw_domain(domain: &JsonValue, path: &str) -> Result<(), RuleRejection> {
    closed(domain, &["chart", "cell"], path)?;
    let cell = required(domain, "cell", path)?;
    closed(cell, &["lo", "hi", "closed"], &format!("{path}.cell"))?;
    let zero = JsonValue::Arr(vec![JsonValue::Str("0".into()), JsonValue::Str("1".into())]);
    let ends = JsonValue::Arr(vec![JsonValue::Bool(true), JsonValue::Bool(true)]);
    if domain.get("chart").and_then(JsonValue::as_str) != Some(CHART)
        || cell.get("lo") != Some(&zero)
        || cell.get("hi") != Some(&zero)
        || cell.get("closed") != Some(&ends)
    {
        return Err(scope(
            path,
            "this profile proves one fixed docking design, encoded by the closed singleton [0,0]",
        ));
    }
    Ok(())
}

fn bind_statement(bundle: &Bundle, limits: &Limits) -> Result<(), RuleRejection> {
    payload_shape(&bundle.proof.payload)?;
    if bundle.claim.kind != "family-inclusion"
        || bundle.claim.horizon != HORIZON
        || !bundle
            .claim
            .quantifiers
            .iter()
            .map(String::as_str)
            .eq(QUANTIFIERS.iter().copied())
        || bundle.claim.cost_bounds.is_some()
        || bundle.claim.unresolved_mass.is_some()
        || !bundle.assumptions.is_empty()
        || !bundle.lineage.alpha_spend.is_empty()
    {
        return Err(scope(
            "claim",
            "only the explicit robust docking inclusion under the exact causal mission prefix is established",
        ));
    }
    if !bundle.proof.side_conditions.is_empty()
        || !bundle.proof.required_side_conditions.is_empty()
        || !bundle
            .proof
            .primitive_equations
            .iter()
            .map(String::as_str)
            .eq(PRIMITIVE_EQUATIONS.iter().copied())
        || bundle.proof.equations_dag.is_some()
    {
        return Err(RuleRejection::new(
            RuleId::SideConditionRejected,
            "proof.primitive_equations",
            "only the declared three-tick dynamics, reading, command bound and terminal equalities are checked",
        ));
    }
    if bundle.definitions.units != "SI"
        || bundle.definitions.frame != FRAME
        || !bundle
            .definitions
            .clocks
            .iter()
            .map(JsonValue::as_str)
            .eq(CLOCKS.iter().copied().map(Some))
        || !bundle
            .definitions
            .ports_ordered
            .iter()
            .map(String::as_str)
            .eq(PORTS.iter().copied())
    {
        return Err(RuleRejection::new(
            RuleId::FieldType,
            "definitions",
            "the docking profile fixes its SI frame, one clock, and one actuator port",
        ));
    }
    let query = parse_canonical(bundle.query.bytes.as_bytes(), limits).map_err(|error| {
        RuleRejection::new(RuleId::QueryMismatch, "query.bytes", error.to_string())
    })?;
    closed(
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
    )?;
    if query.get("schema").and_then(JsonValue::as_str) != Some("frob.mission.query/1")
        || query.get("model").and_then(JsonValue::as_str) != Some(bundle.plant.model.as_str())
        || !array(
            required(&query, "assumptions", "query.assumptions")?,
            "query.assumptions",
        )?
        .is_empty()
        || !array(
            required(&query, "quantifiers", "query.quantifiers")?,
            "query.quantifiers",
        )?
        .iter()
        .map(JsonValue::as_str)
        .eq(QUANTIFIERS.iter().copied().map(Some))
    {
        return Err(RuleRejection::new(
            RuleId::QueryMismatch,
            "query.bytes",
            "the complete model, mission prefix and empty assumptions must match the docking statement",
        ));
    }
    let statement = required(&query, "statement", "query.statement")?;
    closed(statement, &["schema", "profile", "game"], "query.statement")?;
    for key in ["schema", "profile", "game"] {
        if !same(
            required(statement, key, "query.statement")?,
            required(&bundle.proof.payload, key, "proof.payload")?,
        ) {
            return Err(RuleRejection::new(
                RuleId::QueryMismatch,
                format!("proof.payload.{key}"),
                "the entire game must equal the query, including all worlds, timing and exact terminal predicates",
            ));
        }
    }
    let policy_class = required(&query, "policy_class", "query.policy_class")?;
    closed(
        policy_class,
        &["kind", "indexing", "decision_makers", "randomization"],
        "query.policy_class",
    )?;
    if policy_class.get("kind").and_then(JsonValue::as_str) != Some("causal")
        || policy_class.get("indexing").and_then(JsonValue::as_str) != Some("nominal-design")
        || policy_class
            .get("decision_makers")
            .and_then(JsonValue::as_i64)
            != Some(1)
        || policy_class
            .get("randomization")
            .and_then(JsonValue::as_str)
            != Some("none")
    {
        return Err(scope(
            "query.policy_class",
            "the profile requires one deterministic causal decision maker indexed by the known nominal design",
        ));
    }
    validate_raw_domain(required(&query, "domain", "query.domain")?, "query.domain")?;
    if bundle.domain.chart != CHART
        || bundle.domain.cell.lo != [Rational::zero()]
        || bundle.domain.cell.hi != [Rational::zero()]
        || bundle.domain.cell.closed.as_deref() != Some(&[(true, true)])
    {
        return Err(RuleRejection::new(
            RuleId::QueryDomain,
            "domain",
            "bundle and query must have the same fixed docking domain",
        ));
    }
    Ok(())
}

struct Game {
    gains: Vec<Rational>,
    bound: Rational,
    error: Rational,
    arrived: [bool; 2],
}

struct Policy {
    probe: Rational,
    threshold: Rational,
    without_packet: [Rational; 2],
    reading_le: [Rational; 2],
    reading_gt: [Rational; 2],
}

fn scalar(
    value: &JsonValue,
    key: &str,
    path: &str,
    work: &mut ExactWork,
) -> Result<Rational, RuleRejection> {
    let path = format!("{path}.{key}");
    work.parse(required(value, key, &path)?, &path)
}

fn le(a: &Rational, b: &Rational, work: &mut ExactWork, path: &str) -> Result<bool, RuleRejection> {
    // Rational's Ord uses unchecked cross multiplication; bounded subtraction
    // keeps even comparison intermediates inside the caller's arithmetic cap.
    Ok(!work.sub(a, b, path)?.num().is_positive())
}

fn parse_game(value: &JsonValue, work: &mut ExactWork) -> Result<Game, RuleRejection> {
    let path = "proof.payload.game";
    let support = array(required(value, "gain_support", path)?, path)?;
    let mut gains = Vec::with_capacity(support.len());
    for (index, gain) in support.iter().enumerate() {
        let gain = work.parse(gain, &format!("{path}.gain_support[{index}]"))?;
        if !gain.num().is_positive() || gains.iter().any(|previous| previous == &gain) {
            return Err(fail(
                path,
                "gain support must contain unique positive gains",
            ));
        }
        gains.push(gain);
    }
    let bound = scalar(value, "command_bound", path, work)?;
    let error = scalar(value, "reading_error", path, work)?;
    let sample = scalar(value, "packet_sample_time", path, work)?;
    let arrival = scalar(value, "packet_arrival_time", path, work)?;
    let initial_position = scalar(value, "initial_position", path, work)?;
    let initial_velocity = scalar(value, "initial_velocity", path, work)?;
    let terminal_position = scalar(value, "terminal_position", path, work)?;
    let terminal_velocity = scalar(value, "terminal_velocity", path, work)?;
    if sample != Rational::one()
        || initial_position != Rational::zero()
        || initial_velocity != Rational::zero()
        || terminal_position != Rational::one()
        || terminal_velocity != Rational::zero()
    {
        return Err(scope(
            path,
            "the profile fixes sampling at t=1, initial (0,0), and terminal (1,0)",
        ));
    }
    let half = work.parse(&JsonValue::Str("1/2".into()), path)?;
    if !le(&half, &bound, work, path)? || !le(&bound, &Rational::one(), work, path)? {
        return Err(scope(
            path,
            "the docking fixture requires 1/2 <= command_bound <= 1",
        ));
    }
    if error.num().is_negative() {
        return Err(fail(path, "reading error radius must be nonnegative"));
    }
    if !le(&sample, &arrival, work, path)? {
        return Err(scope(path, "the packet cannot arrive before it is sampled"));
    }
    Ok(Game {
        gains,
        bound,
        error,
        arrived: [
            le(&arrival, &Rational::one(), work, path)?,
            le(&arrival, &Rational::from_i64(2), work, path)?,
        ],
    })
}

fn command_pair(
    value: &JsonValue,
    key: &str,
    work: &mut ExactWork,
) -> Result<[Rational; 2], RuleRejection> {
    let path = format!("proof.payload.policy.{key}");
    let pair = array(required(value, key, &path)?, &path)?;
    if pair.len() != 2 {
        return Err(fail(
            &path,
            "one command is required for each of decisions 1 and 2",
        ));
    }
    Ok([
        work.parse(&pair[0], &format!("{path}[0]"))?,
        work.parse(&pair[1], &format!("{path}[1]"))?,
    ])
}

fn check_command(
    command: &Rational,
    bound: &Rational,
    work: &mut ExactWork,
    path: &str,
) -> Result<(), RuleRejection> {
    if !le(&bound.negate(), command, work, path)? || !le(command, bound, work, path)? {
        return Err(fail(
            path,
            "a candidate command exceeds the exact actuator bound",
        ));
    }
    Ok(())
}

fn parse_policy(
    value: &JsonValue,
    game: &Game,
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
    check_command(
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
        for (index, command) in pair.iter().enumerate() {
            check_command(
                command,
                &game.bound,
                work,
                &format!("{path}.{name}[{index}]"),
            )?;
        }
    }
    Ok(policy)
}

fn commands(game: &Game, policy: &Policy, lower: bool) -> [Rational; 3] {
    let observed = if lower {
        &policy.reading_le
    } else {
        &policy.reading_gt
    };
    [
        policy.probe.clone(),
        if game.arrived[0] {
            &observed[0]
        } else {
            &policy.without_packet[0]
        }
        .clone(),
        if game.arrived[1] {
            &observed[1]
        } else {
            &policy.without_packet[1]
        }
        .clone(),
    ]
}

fn replay(
    gain: &Rational,
    commands: &[Rational; 3],
    work: &mut ExactWork,
    path: &str,
) -> Result<(Rational, Rational), RuleRejection> {
    let half = work.parse(&JsonValue::Str("1/2".into()), path)?;
    let mut position = Rational::zero();
    let mut velocity = Rational::zero();
    for command in commands {
        let acceleration = work.mul(gain, command, path)?;
        let half_acceleration = work.mul(&acceleration, &half, path)?;
        let displacement = work.add(&velocity, &half_acceleration, path)?;
        position = work.add(&position, &displacement, path)?;
        velocity = work.add(&velocity, &acceleration, path)?;
    }
    if position != Rational::one() || velocity != Rational::zero() {
        return Err(fail(
            path,
            format!(
                "reachable execution ends at ({}, {}), required (1, 0)",
                position.to_slash_string(),
                velocity.to_slash_string()
            ),
        ));
    }
    Ok((position, velocity))
}

/// Check a candidate's complete continuous-error game by exact replay. This
/// payload-only API does not establish bundle, model, or query binding.
pub fn recompute_game(payload: &JsonValue, limits: &Limits) -> Result<GameReplay, RuleRejection> {
    payload_shape(payload)?;
    let raw_game = required(payload, "game", "proof.payload.game")?;
    let gains = array(
        required(raw_game, "gain_support", "proof.payload.game.gain_support")?,
        "proof.payload.game.gain_support",
    )?;
    if gains.is_empty() {
        return Err(fail(
            "proof.payload.game.gain_support",
            "the admitted world set cannot be empty",
        ));
    }
    if gains.len() > MAX_WORLDS {
        return Err(RuleRejection::new(
            RuleId::LimitsExceeded,
            "proof.payload.game.gain_support",
            "the docking profile admits at most 64 worlds",
        ));
    }
    // Eight fixed/scalar game inputs, two policy scalars and three command pairs.
    // Count numerator and denominator, including implicit denominators of one.
    let numeric_entries = 2 * (gains.len() + 16);
    if numeric_entries
        > limits
            .max_numeric_entries
            .min(COMPILED_LIMITS.max_numeric_entries)
    {
        return Err(RuleRejection::new(
            RuleId::LimitsExceeded,
            "proof.payload",
            "docking payload exceeds the numeric-entry limit",
        ));
    }
    let mut work = ExactWork::new(limits);
    let game = parse_game(raw_game, &mut work)?;
    let policy = parse_policy(
        required(payload, "policy", "proof.payload.policy")?,
        &game,
        &mut work,
    )?;
    let mut error_vertices = Vec::with_capacity(2 * game.gains.len());
    let mut reachable_branches = 0;
    for (world, gain) in game.gains.iter().enumerate() {
        let path = format!("proof.payload.game.gain_support[{world}]");
        let true_reading = work.mul(gain, &policy.probe, &path)?;
        let lower_reading = work.sub(&true_reading, &game.error, &path)?;
        let upper_reading = work.add(&true_reading, &game.error, &path)?;
        let lower_reachable = le(&lower_reading, &policy.threshold, &mut work, &path)?;
        let upper_reachable = !le(&upper_reading, &policy.threshold, &mut work, &path)?;
        // The closed range is covered by y <= threshold and y > threshold.
        // Commands are constant within either branch after arrival, and common
        // before arrival. Thus these replays cover every real reading error.
        for (lower, reachable) in [(true, lower_reachable), (false, upper_reachable)] {
            if reachable {
                replay(gain, &commands(&game, &policy, lower), &mut work, &path)?;
                reachable_branches += 1;
            }
        }
        // Recompute both vertices rather than copying successful branch states.
        for error in [game.error.negate(), game.error.clone()] {
            let reading = work.add(&true_reading, &error, &path)?;
            let lower = le(&reading, &policy.threshold, &mut work, &path)?;
            let commands = commands(&game, &policy, lower);
            let (position, velocity) = replay(gain, &commands, &mut work, &path)?;
            error_vertices.push(Replay {
                world,
                gain: gain.clone(),
                error,
                reading,
                commands,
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
