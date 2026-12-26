//! Independent writer for the closed three-tick `finite-game` docking profile.
//!
//! Inputs describe a complete game and a supplied threshold policy. The writer
//! preserves false policies for the separate auditor to reject; it never replays
//! the dynamics, checks causality, or returns audited evidence. No general mission
//! proof object or additional metadata is accepted and then silently omitted.

use std::fmt;

use frob_core::auth::NoAuthorization;
use frob_core::canon::{CanonError, CanonInt, CanonWriter, Object, Value};
use frob_core::evidence::EvidenceClass;
use frob_core::id::{Blake3, CanonicalBytes, hash_blob};
use frob_core::proof::Ratio;

pub use super::mission::RationalInterval;
use super::mission::WrittenBundle;

const PAYLOAD_SCHEMA: &str = "frob.cert.payload.finite-game/1";
const ALIAS_PAYLOAD_SCHEMA: &str = "frob.cert.payload.alias-pair/1";
const PROFILE: &str = "three-tick-docking";
const FRAME: &str = "docking rail 1D, +x toward dock";
const DOMAIN_CHART: &str = "fixed three-tick docking design";
const COMMAND_BOUND_INTERVAL_CHART: &str = "three-tick docking command_bound interval";
const READING_ERROR_INTERVAL_CHART: &str = "three-tick docking reading_error interval";
const HORIZON: &str = "three-unit-ticks";
const MAX_GAINS: usize = 64;
const MAX_MODEL_BYTES: usize = 4096;
const QUANTIFIERS: &[&str] = &[
    "exists_causal_policy_per_design",
    "forall_admitted_worlds",
    "forall_admitted_executions",
];
const PRIMITIVE_EQUATIONS: &[&str] = &[
    "v[k+1] = v[k] + gain*u[k]",
    "x[k+1] = x[k] + v[k] + gain*u[k]/2",
    "reading = v[1] + error",
    "abs(u[k]) <= command_bound",
    "x[3] == 1",
    "v[3] == 0",
];

/// Mathematical model identity and requested candidate class. The caller must
/// already account for the evidence class of its inputs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DockingContext {
    pub model: String,
    pub class: EvidenceClass,
}

/// A cart starts at rest at zero and takes three one-second command intervals.
/// A positive gain is chosen from `gains` and fixed for the whole execution.
/// The sole packet samples velocity at time 1 with additive error in the closed
/// interval `[-reading_error, reading_error]`, and arrives at the declared time.
/// The exact terminal target is position 1 and velocity 0, in the fixed SI frame.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DockingGame {
    pub gains: Vec<Ratio>,
    /// The admitted profile requires 1/2 <= command_bound <= 1.
    pub command_bound: Ratio,
    pub reading_error: Ratio,
    /// Arrival at a decision time is available for that decision; must be >= 1.
    pub packet_arrival_time: Ratio,
}

/// Candidate commands for decisions at times 0, 1, and 2.
///
/// `probe` is the time-0 command. At each later decision, use the corresponding
/// `without_packet` entry until the packet arrives. Afterwards use `reading_le`
/// when the sampled reading is <= `threshold`, otherwise `reading_gt`. Values
/// are preserved even when they violate command bounds or the terminal target.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ThresholdPolicy {
    pub probe: Ratio,
    pub threshold: Ratio,
    pub without_packet: [Ratio; 2],
    pub reading_le: [Ratio; 2],
    pub reading_gt: [Ratio; 2],
}

/// Parameter domain claimed by a three-tick docking certificate bundle.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DockingDomain {
    /// Fixed single docking design encoded by the closed singleton `[0, 0]`.
    Fixed,
    /// Exact 1D `command_bound` interval `<lower, upper>` at fixed `reading_error`.
    CommandBound(RationalInterval),
    /// Exact 1D `reading_error` interval `<lower, upper>` at fixed `command_bound`.
    ReadingError(RationalInterval),
}

/// Complete input to the serialization-only docking writer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DockingBundleInput {
    pub context: DockingContext,
    pub game: DockingGame,
    pub policy: ThresholdPolicy,
}

/// A profile/representation error, never a policy or game verdict.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DockingError {
    InvalidInput { field: &'static str, detail: String },
    Canonical(CanonError),
}

impl fmt::Display for DockingError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidInput { field, detail } => write!(f, "invalid {field}: {detail}"),
            Self::Canonical(error) => write!(f, "cannot write canonical bundle: {error}"),
        }
    }
}

impl std::error::Error for DockingError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Canonical(error) => Some(error),
            _ => None,
        }
    }
}

impl From<CanonError> for DockingError {
    fn from(error: CanonError) -> Self {
        Self::Canonical(error)
    }
}

fn invalid(field: &'static str, detail: impl Into<String>) -> DockingError {
    DockingError::InvalidInput {
        field,
        detail: detail.into(),
    }
}

fn validate(input: &DockingBundleInput) -> Result<(), DockingError> {
    if input.context.model.trim().is_empty() || input.context.model.len() > MAX_MODEL_BYTES {
        return Err(invalid(
            "context.model",
            "expected 1 through 4096 UTF-8 bytes",
        ));
    }
    if input.context.class > EvidenceClass::Certified {
        return Err(invalid(
            "context.class",
            "finite-game supports at most Certified",
        ));
    }
    if input.game.gains.is_empty() || input.game.gains.len() > MAX_GAINS {
        return Err(invalid("game.gains", "expected 1 through 64 gains"));
    }
    for (index, gain) in input.game.gains.iter().enumerate() {
        if *gain <= Ratio::zero() || input.game.gains[..index].contains(gain) {
            return Err(invalid("game.gains", "gains must be positive and unique"));
        }
    }
    if input.game.command_bound < Ratio::new(1, 2).expect("constant nonzero denominator")
        || input.game.command_bound > Ratio::one()
    {
        return Err(invalid("game.command_bound", "expected 1/2 <= bound <= 1"));
    }
    if input.game.reading_error.is_neg() {
        return Err(invalid(
            "game.reading_error",
            "error radius must be nonnegative",
        ));
    }
    if input.game.packet_arrival_time < Ratio::one() {
        return Err(invalid(
            "game.packet_arrival_time",
            "packet cannot arrive before its time-1 sample",
        ));
    }
    Ok(())
}

fn validate_domain(domain: &DockingDomain) -> Result<(), DockingError> {
    let interval = match domain {
        DockingDomain::Fixed => return Ok(()),
        DockingDomain::CommandBound(iv) | DockingDomain::ReadingError(iv) => iv,
    };
    if interval.lower > interval.upper
        || (interval.lower == interval.upper && !(interval.lower_closed && interval.upper_closed))
    {
        return Err(invalid(
            "domain",
            "the rational interval is reversed or empty",
        ));
    }
    Ok(())
}

fn canonical(
    write: impl FnOnce(Value<'_>) -> Result<(), CanonError>,
) -> Result<CanonicalBytes, DockingError> {
    let mut writer = CanonWriter::new();
    write(writer.value()?)?;
    Ok(writer.finish()?)
}

fn write_ratio(number: Ratio, out: Value<'_>) -> Result<(), CanonError> {
    out.rational_slash(
        &CanonInt::from_i128(number.numer()),
        &CanonInt::from_u128(number.denom()),
    )
}

fn write_ratios(numbers: &[Ratio], out: Value<'_>) -> Result<(), CanonError> {
    out.array(|array| {
        for number in numbers {
            array.push(|value| write_ratio(*number, value))?;
        }
        Ok(())
    })
}

fn write_strings(strings: &[&str], out: Value<'_>) -> Result<(), CanonError> {
    out.array(|array| {
        for string in strings {
            array.push_str(string);
        }
        Ok(())
    })
}

fn write_pair(number: Ratio, out: Value<'_>) -> Result<(), CanonError> {
    out.rational_pair(
        &CanonInt::from_i128(number.numer()),
        &CanonInt::from_u128(number.denom()),
    )
}

fn write_domain(domain: &DockingDomain, out: Value<'_>) -> Result<(), CanonError> {
    let (chart, lower, upper, lower_closed, upper_closed) = match domain {
        DockingDomain::Fixed => (DOMAIN_CHART, Ratio::zero(), Ratio::zero(), true, true),
        DockingDomain::CommandBound(iv) => (
            COMMAND_BOUND_INTERVAL_CHART,
            iv.lower,
            iv.upper,
            iv.lower_closed,
            iv.upper_closed,
        ),
        DockingDomain::ReadingError(iv) => (
            READING_ERROR_INTERVAL_CHART,
            iv.lower,
            iv.upper,
            iv.lower_closed,
            iv.upper_closed,
        ),
    };
    out.object(|object| {
        object.str("chart", chart)?;
        object.object("cell", |cell| {
            cell.member("lo", |value| write_pair(lower, value))?;
            cell.member("hi", |value| write_pair(upper, value))?;
            cell.array("closed", |array| {
                array.push_bool(lower_closed);
                array.push_bool(upper_closed);
                Ok(())
            })
        })
    })
}

fn write_policy_class(out: Value<'_>) -> Result<(), CanonError> {
    out.object(|object| {
        object.str("kind", "causal")?;
        object.str("indexing", "nominal-design")?;
        object.int53("decision_makers", 1)?;
        object.str("randomization", "none")
    })
}

fn write_game(game: &DockingGame, out: Value<'_>) -> Result<(), CanonError> {
    out.object(|object| {
        object.member("gain_support", |value| write_ratios(&game.gains, value))?;
        object.str("gain_persistence", "fixed-per-execution")?;
        object.member("command_bound", |value| {
            write_ratio(game.command_bound, value)
        })?;
        object.member("reading_error", |value| {
            write_ratio(game.reading_error, value)
        })?;
        object.str("packet_sample_time", "1")?;
        object.member("packet_arrival_time", |value| {
            write_ratio(game.packet_arrival_time, value)
        })?;
        object.str("initial_position", "0")?;
        object.str("initial_velocity", "0")?;
        object.str("terminal_position", "1")?;
        object.str("terminal_velocity", "0")?;
        object.str("terminal_comparator", "==")
    })
}

fn write_statement(game: &DockingGame, object: &mut Object<'_>) -> Result<(), CanonError> {
    object.str("schema", PAYLOAD_SCHEMA)?;
    object.str("profile", PROFILE)?;
    object.member("game", |value| write_game(game, value))
}

fn write_policy(policy: &ThresholdPolicy, out: Value<'_>) -> Result<(), CanonError> {
    out.object(|object| {
        object.member("probe", |value| write_ratio(policy.probe, value))?;
        object.member("threshold", |value| write_ratio(policy.threshold, value))?;
        object.member("without_packet", |value| {
            write_ratios(&policy.without_packet, value)
        })?;
        object.member("reading_le", |value| {
            write_ratios(&policy.reading_le, value)
        })?;
        object.member("reading_gt", |value| {
            write_ratios(&policy.reading_gt, value)
        })
    })
}

fn write_query(
    input: &DockingBundleInput,
    domain: &DockingDomain,
    out: Value<'_>,
) -> Result<(), CanonError> {
    out.object(|query| {
        query.str("schema", "frob.mission.query/1")?;
        query.str("model", &input.context.model)?;
        query.array("assumptions", |_| Ok(()))?;
        query.member("domain", |value| write_domain(domain, value))?;
        query.member("policy_class", write_policy_class)?;
        query.member("quantifiers", |value| write_strings(QUANTIFIERS, value))?;
        query.object("statement", |object| write_statement(&input.game, object))
    })
}

fn write_bundle(
    input: &DockingBundleInput,
    domain: &DockingDomain,
    query: &str,
    query_digest: Blake3,
    policy_digest: Blake3,
    merkle_root: &str,
    out: Value<'_>,
) -> Result<(), CanonError> {
    out.object(|bundle| {
        bundle.str("schema", "frob.cert/1")?;
        bundle.object("claim", |claim| {
            claim.str("kind", "family-inclusion")?;
            claim.str("class", input.context.class.as_str())?;
            claim.str("horizon", HORIZON)?;
            claim.member("quantifiers", |value| write_strings(QUANTIFIERS, value))
        })?;
        bundle.object("query", |object| {
            object.str("bytes", query)?;
            object.str("blake3", &query_digest.to_hex())
        })?;
        bundle.object("definitions", |definitions| {
            definitions.str("units", "SI")?;
            definitions.str("frame", FRAME)?;
            definitions.member("clocks", |value| write_strings(&["docking-clock"], value))?;
            definitions.member("ports_ordered", |value| write_strings(&["actuator"], value))
        })?;
        bundle.array("assumptions", |_| Ok(()))?;
        bundle.object("plant", |plant| {
            plant.str("model", &input.context.model)?;
            plant.str("policy_class", &policy_digest.to_hex())
        })?;
        bundle.member("domain", |value| write_domain(domain, value))?;
        bundle.object("proof", |proof| {
            proof.str("kind", "finite-game")?;
            proof.int53("version", 1)?;
            proof.member("primitive_equations", |value| {
                write_strings(PRIMITIVE_EQUATIONS, value)
            })?;
            proof.object("payload", |payload| {
                write_statement(&input.game, payload)?;
                payload.member("policy", |value| write_policy(&input.policy, value))
            })
        })?;
        bundle.object("checker", |checker| {
            checker.str("name", "frob-verify")?;
            checker.str("build", "0.0.1")
        })?;
        bundle.str("expected_verdict", "accept")?;
        bundle.object("lineage", |lineage| {
            lineage.str("merkle_root", merkle_root)?;
            lineage.array("alpha_spend", |_| Ok(()))
        })?;
        bundle.object("authorization", |authorization| {
            let flags = NoAuthorization::VALUE;
            authorization.bool("execution_authorized", flags.execution_authorized.as_bool())?;
            authorization.bool(
                "hardware_safety_signoff",
                flags.hardware_safety_signoff.as_bool(),
            )?;
            authorization.bool(
                "sim_to_real_certified",
                flags.sim_to_real_certified.as_bool(),
            )
        })?;
        bundle.object("review", |review| review.bool("equations_reviewed", false))
    })
}

/// Serialize a threshold-policy candidate and its exact matching game query for the
/// fixed single-design docking chart.
///
/// This does not test command bounds, terminal success, information separation,
/// or packet timing. Structurally valid losing policies remain serializable.
pub fn write_docking_bundle(input: &DockingBundleInput) -> Result<WrittenBundle, DockingError> {
    write_docking_interval_bundle(input, &DockingDomain::Fixed)
}

/// Serialize a threshold-policy candidate and its exact matching game query over an
/// explicit fixed or 1D interval docking domain (`command_bound` or `reading_error`).
///
/// Serialization never checks policy validity across the interval; mathematically false
/// interval claims remain serializable so `frob-verify` independently rejects them.
pub fn write_docking_interval_bundle(
    input: &DockingBundleInput,
    domain: &DockingDomain,
) -> Result<WrittenBundle, DockingError> {
    validate(input)?;
    validate_domain(domain)?;
    let policy = canonical(write_policy_class)?;
    let policy_digest = hash_blob(policy.as_bytes());
    let query = canonical(|value| write_query(input, domain, value))?;
    let query_digest = hash_blob(query.as_bytes());
    let preimage = canonical(|value| {
        write_bundle(
            input,
            domain,
            query.as_str(),
            query_digest,
            policy_digest,
            "",
            value,
        )
    })?;
    let merkle_root = hash_blob(preimage.as_bytes());
    let bundle = canonical(|value| {
        write_bundle(
            input,
            domain,
            query.as_str(),
            query_digest,
            policy_digest,
            &merkle_root.to_hex(),
            value,
        )
    })?;
    let bundle_digest = hash_blob(bundle.as_bytes());
    Ok(WrittenBundle {
        bundle_bytes: bundle.into_bytes(),
        query_bytes: query.into_bytes(),
        bundle_digest,
        query_digest,
        merkle_root,
    })
}

/// Reason classification for a docking `alias-pair` exclusion certificate.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AliasPairReason {
    LatePacket,
    MergedObservations,
    EmptyProbeIntersection,
    ObservationOverlap,
}

impl AliasPairReason {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::LatePacket => "late-packet",
            Self::MergedObservations => "merged-observations",
            Self::EmptyProbeIntersection => "empty-probe-intersection",
            Self::ObservationOverlap => "observation-overlap",
        }
    }
}

/// Witness payload for an `alias-pair` docking exclusion candidate.
/// Values are preserved verbatim for the independent auditor to accept or reject.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AliasPairWitness {
    pub gain_a: Ratio,
    pub gain_b: Ratio,
    pub reason: AliasPairReason,
    pub probe: Ratio,
    pub shared_reading: Ratio,
}

/// Complete input to the serialization-only docking `alias-pair` exclusion writer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DockingExclusionInput {
    pub context: DockingContext,
    pub game: DockingGame,
    /// When true, sets `"observation_channel": "merged"` on both query and payload game.
    pub merged_observations: bool,
    pub witness: AliasPairWitness,
}

fn validate_exclusion(input: &DockingExclusionInput) -> Result<(), DockingError> {
    if input.context.model.trim().is_empty() || input.context.model.len() > MAX_MODEL_BYTES {
        return Err(invalid(
            "context.model",
            "expected 1 through 4096 UTF-8 bytes",
        ));
    }
    if input.context.class > EvidenceClass::Certified {
        return Err(invalid(
            "context.class",
            "alias-pair supports at most Certified",
        ));
    }
    if input.game.gains.len() < 2 || input.game.gains.len() > MAX_GAINS {
        return Err(invalid("game.gains", "expected 2 through 64 gains"));
    }
    for (index, gain) in input.game.gains.iter().enumerate() {
        if *gain <= Ratio::zero() || input.game.gains[..index].contains(gain) {
            return Err(invalid("game.gains", "gains must be positive and unique"));
        }
    }
    if input.game.command_bound < Ratio::new(1, 2).expect("constant nonzero denominator")
        || input.game.command_bound > Ratio::one()
    {
        return Err(invalid("game.command_bound", "expected 1/2 <= bound <= 1"));
    }
    if input.game.reading_error.is_neg() {
        return Err(invalid(
            "game.reading_error",
            "error radius must be nonnegative",
        ));
    }
    if input.game.packet_arrival_time < Ratio::one() {
        return Err(invalid(
            "game.packet_arrival_time",
            "packet cannot arrive before its time-1 sample",
        ));
    }
    Ok(())
}

fn write_alias_game(game: &DockingGame, merged: bool, out: Value<'_>) -> Result<(), CanonError> {
    out.object(|object| {
        object.member("gain_support", |value| write_ratios(&game.gains, value))?;
        object.str("gain_persistence", "fixed-per-execution")?;
        object.member("command_bound", |value| {
            write_ratio(game.command_bound, value)
        })?;
        object.member("reading_error", |value| {
            write_ratio(game.reading_error, value)
        })?;
        object.str("packet_sample_time", "1")?;
        object.member("packet_arrival_time", |value| {
            write_ratio(game.packet_arrival_time, value)
        })?;
        object.str("initial_position", "0")?;
        object.str("initial_velocity", "0")?;
        object.str("terminal_position", "1")?;
        object.str("terminal_velocity", "0")?;
        object.str("terminal_comparator", "==")?;
        if merged {
            object.str("observation_channel", "merged")?;
        }
        Ok(())
    })
}

fn write_alias_statement(
    game: &DockingGame,
    merged: bool,
    object: &mut Object<'_>,
) -> Result<(), CanonError> {
    object.str("schema", ALIAS_PAYLOAD_SCHEMA)?;
    object.str("profile", PROFILE)?;
    object.member("game", |value| write_alias_game(game, merged, value))
}

fn write_alias_witness(witness: &AliasPairWitness, out: Value<'_>) -> Result<(), CanonError> {
    out.object(|object| {
        object.member("gain_a", |value| write_ratio(witness.gain_a, value))?;
        object.member("gain_b", |value| write_ratio(witness.gain_b, value))?;
        object.member("probe", |value| write_ratio(witness.probe, value))?;
        object.str("reason", witness.reason.as_str())?;
        object.member("shared_reading", |value| {
            write_ratio(witness.shared_reading, value)
        })
    })
}

fn write_alias_query(
    input: &DockingExclusionInput,
    domain: &DockingDomain,
    out: Value<'_>,
) -> Result<(), CanonError> {
    out.object(|query| {
        query.str("schema", "frob.mission.query/1")?;
        query.str("model", &input.context.model)?;
        query.array("assumptions", |_| Ok(()))?;
        query.member("domain", |value| write_domain(domain, value))?;
        query.member("policy_class", write_policy_class)?;
        query.member("quantifiers", |value| write_strings(QUANTIFIERS, value))?;
        query.object("statement", |object| {
            write_alias_statement(&input.game, input.merged_observations, object)
        })
    })
}

fn write_alias_bundle_doc(
    input: &DockingExclusionInput,
    domain: &DockingDomain,
    query: &str,
    query_digest: Blake3,
    policy_digest: Blake3,
    merkle_root: &str,
    out: Value<'_>,
) -> Result<(), CanonError> {
    out.object(|bundle| {
        bundle.str("schema", "frob.cert/1")?;
        bundle.object("claim", |claim| {
            claim.str("kind", "family-exclusion")?;
            claim.str("class", input.context.class.as_str())?;
            claim.str("horizon", HORIZON)?;
            claim.member("quantifiers", |value| write_strings(QUANTIFIERS, value))
        })?;
        bundle.object("query", |object| {
            object.str("bytes", query)?;
            object.str("blake3", &query_digest.to_hex())
        })?;
        bundle.object("definitions", |definitions| {
            definitions.str("units", "SI")?;
            definitions.str("frame", FRAME)?;
            definitions.member("clocks", |value| write_strings(&["docking-clock"], value))?;
            definitions.member("ports_ordered", |value| write_strings(&["actuator"], value))
        })?;
        bundle.array("assumptions", |_| Ok(()))?;
        bundle.object("plant", |plant| {
            plant.str("model", &input.context.model)?;
            plant.str("policy_class", &policy_digest.to_hex())
        })?;
        bundle.member("domain", |value| write_domain(domain, value))?;
        bundle.object("proof", |proof| {
            proof.str("kind", "alias-pair")?;
            proof.int53("version", 1)?;
            proof.member("primitive_equations", |value| {
                write_strings(PRIMITIVE_EQUATIONS, value)
            })?;
            proof.object("payload", |payload| {
                write_alias_statement(&input.game, input.merged_observations, payload)?;
                payload.member("witness", |value| {
                    write_alias_witness(&input.witness, value)
                })
            })
        })?;
        bundle.object("checker", |checker| {
            checker.str("name", "frob-verify")?;
            checker.str("build", "0.0.1")
        })?;
        bundle.str("expected_verdict", "accept")?;
        bundle.object("lineage", |lineage| {
            lineage.str("merkle_root", merkle_root)?;
            lineage.array("alpha_spend", |_| Ok(()))
        })?;
        bundle.object("authorization", |authorization| {
            let flags = NoAuthorization::VALUE;
            authorization.bool("execution_authorized", flags.execution_authorized.as_bool())?;
            authorization.bool(
                "hardware_safety_signoff",
                flags.hardware_safety_signoff.as_bool(),
            )?;
            authorization.bool(
                "sim_to_real_certified",
                flags.sim_to_real_certified.as_bool(),
            )
        })?;
        bundle.object("review", |review| review.bool("equations_reviewed", false))
    })
}

/// Serialize a docking `alias-pair` exclusion candidate and its exact matching game query
/// for the fixed single-design docking chart.
///
/// Serialization never checks whether the worlds actually alias; invalid or false
/// witnesses remain serializable so `frob-verify` independently rejects them.
pub fn write_alias_pair_bundle(
    input: &DockingExclusionInput,
) -> Result<WrittenBundle, DockingError> {
    write_alias_pair_interval_bundle(input, &DockingDomain::Fixed)
}

/// Serialize a docking `alias-pair` exclusion candidate and its exact matching game query
/// over an explicit fixed or 1D interval docking domain (`command_bound` or `reading_error`).
///
/// Serialization never checks exclusion across the interval; mathematically false
/// interval claims remain serializable so `frob-verify` independently rejects them.
pub fn write_alias_pair_interval_bundle(
    input: &DockingExclusionInput,
    domain: &DockingDomain,
) -> Result<WrittenBundle, DockingError> {
    validate_exclusion(input)?;
    validate_domain(domain)?;
    let policy = canonical(write_policy_class)?;
    let policy_digest = hash_blob(policy.as_bytes());
    let query = canonical(|value| write_alias_query(input, domain, value))?;
    let query_digest = hash_blob(query.as_bytes());
    let preimage = canonical(|value| {
        write_alias_bundle_doc(
            input,
            domain,
            query.as_str(),
            query_digest,
            policy_digest,
            "",
            value,
        )
    })?;
    let merkle_root = hash_blob(preimage.as_bytes());
    let bundle = canonical(|value| {
        write_alias_bundle_doc(
            input,
            domain,
            query.as_str(),
            query_digest,
            policy_digest,
            &merkle_root.to_hex(),
            value,
        )
    })?;
    let bundle_digest = hash_blob(bundle.as_bytes());
    Ok(WrittenBundle {
        bundle_bytes: bundle.into_bytes(),
        query_bytes: query.into_bytes(),
        bundle_digest,
        query_digest,
        merkle_root,
    })
}
