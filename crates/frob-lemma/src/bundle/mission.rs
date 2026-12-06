//! Independent writer for the admitted `lp-farkas` mathematical profiles (BD-133).
//!
//! Inputs explicitly declare the complete normalized linear system, force box,
//! ordered ports, independent authority, and either a fixed RHS or an affine RHS
//! over one rational interval. No arbitrary `ProofObject` or extra model metadata
//! is accepted, so assumptions, frames, or equations cannot be silently dropped.
//!
//! The writer checks representability and shape, not separation. A bad dual or a
//! closed threshold still produces a bundle for the independent auditor to reject.
//! The requested evidence class is preserved up to `Certified`; it is a claim in
//! the candidate bundle, not an audit result or physical-model qualification.
//! Review remains false and all authorization flags are the core constant-false
//! type. No host, path, timestamp, or worker identity enters the canonical bytes.

use std::fmt;

use frob_core::auth::NoAuthorization;
use frob_core::canon::{CanonError, CanonInt, CanonWriter, Object, Value};
use frob_core::evidence::EvidenceClass;
use frob_core::id::{Blake3, CanonicalBytes, hash_blob};
use frob_core::proof::{OrderedPorts, Ratio};

const PAYLOAD_SCHEMA: &str = "frob.cert.payload.lp-farkas/1";
const FRAME: &str = "scaled linear equations in force units";
const FIXED_CHART: &str = "fixed box linear system";
const AFFINE_CHART: &str = "affine box linear system";
const AFFINE_PROFILE: &str = "affine-rhs-interval";
const QUANTIFIERS: &[&str] = &[
    "exists_causal_policy_per_design",
    "forall_admitted_worlds",
    "forall_admitted_executions",
];
const FORCE_BOX_EQUATION: &str = "force_floors_newton <= f <= capacities_newton";
const MAX_DIMENSION: usize = 64;
const MAX_MODEL_BYTES: usize = 4096;
const MAX_PORT_BYTES: usize = 4096;

/// The sole authority model represented by this writer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ForceAuthority {
    IndependentNormalForce,
}

impl ForceAuthority {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::IndependentNormalForce => "independent-normal-force",
        }
    }
}

/// Unit of the one named affine parameter. RHS entries are normalized to newtons.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ParameterUnit {
    Dimensionless,
    InverseMetre,
}

impl ParameterUnit {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Dimensionless => "1",
            Self::InverseMetre => "1/m",
        }
    }
}

/// Explicit mathematical-model identity, port order, authority and requested class.
///
/// `class` must already reflect the caller's evidence. This API accepts no input
/// evidence records and does not derive a class for a physical robot or model.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FarkasContext {
    pub model: String,
    pub ports: OrderedPorts,
    pub authority: ForceAuthority,
    pub class: EvidenceClass,
}

/// Bounded ASCII identifier and declared SI unit for the affine parameter.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AffineParameter {
    pub name: String,
    pub unit: ParameterUnit,
}

/// One nonempty rational interval with explicit endpoint membership.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RationalInterval {
    pub lower: Ratio,
    pub upper: Ratio,
    pub lower_closed: bool,
    pub upper_closed: bool,
}

/// Structurally fixed or affine RHS. General expression DAGs and variable duals
/// are intentionally unrepresentable in this first writer API.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FarkasRhs {
    Fixed {
        rhs_newton: Vec<Ratio>,
    },
    Affine {
        parameter: AffineParameter,
        offset: Vec<Ratio>,
        slope: Vec<Ratio>,
        domain: RationalInterval,
    },
}

/// Complete candidate box-separation certificate input.
///
/// `matrix` is fixed and row-major; its columns follow `context.ports` exactly.
/// Forces, floors, capacities and RHS values use newtons in the declared scaled
/// equations. A single constant `multipliers` vector applies to the whole domain.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FarkasBundleInput {
    pub context: FarkasContext,
    pub matrix: Vec<Vec<Ratio>>,
    pub capacities_newton: Vec<Ratio>,
    pub force_floors_newton: Vec<Ratio>,
    pub multipliers: Vec<Ratio>,
    pub rhs: FarkasRhs,
}

/// Candidate canonical artifacts and their independently constructed integrity
/// digests. This type does not carry an auditor verdict.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WrittenBundle {
    pub bundle_bytes: Vec<u8>,
    pub query_bytes: Vec<u8>,
    /// Plain BLAKE3 of the complete final bundle bytes.
    pub bundle_digest: Blake3,
    /// Plain BLAKE3 of the canonical query bytes embedded in the bundle.
    pub query_digest: Blake3,
    /// The single Merkle leaf: BLAKE3 of the bundle with an empty root field.
    pub merkle_root: Blake3,
}

/// An input cannot be represented by this explicit profile, or canonical writing
/// failed. No variant represents a mathematical separation verdict.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BundleError {
    InvalidInput { field: &'static str, detail: String },
    Canonical(CanonError),
}

impl fmt::Display for BundleError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidInput { field, detail } => write!(f, "invalid {field}: {detail}"),
            Self::Canonical(error) => write!(f, "cannot write canonical bundle: {error}"),
        }
    }
}

impl std::error::Error for BundleError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Canonical(error) => Some(error),
            Self::InvalidInput { .. } => None,
        }
    }
}

impl From<CanonError> for BundleError {
    fn from(error: CanonError) -> Self {
        Self::Canonical(error)
    }
}

fn invalid(field: &'static str, detail: impl Into<String>) -> BundleError {
    BundleError::InvalidInput {
        field,
        detail: detail.into(),
    }
}

fn require_length(
    field: &'static str,
    observed: usize,
    expected: usize,
) -> Result<(), BundleError> {
    if observed != expected {
        return Err(invalid(
            field,
            format!("expected {expected} entries, found {observed}"),
        ));
    }
    Ok(())
}

fn validate_input(input: &FarkasBundleInput) -> Result<(), BundleError> {
    if input.context.model.trim().is_empty() || input.context.model.len() > MAX_MODEL_BYTES {
        return Err(invalid(
            "context.model",
            "expected a nonempty identifier of at most 4096 bytes",
        ));
    }
    if input.context.class > EvidenceClass::Certified {
        return Err(invalid(
            "context.class",
            "lp-farkas supports at most Certified",
        ));
    }
    let rows = input.matrix.len();
    let ports = input.context.ports.len();
    if rows == 0 || rows > MAX_DIMENSION || ports == 0 || ports > MAX_DIMENSION {
        return Err(invalid(
            "matrix",
            "expected between 1 and 64 rows and ordered ports",
        ));
    }
    if input
        .context
        .ports
        .as_slice()
        .iter()
        .any(|port| port.as_str().len() > MAX_PORT_BYTES)
    {
        return Err(invalid(
            "context.ports",
            "each port identifier must fit in 4096 bytes",
        ));
    }
    for row in &input.matrix {
        require_length("matrix row", row.len(), ports)?;
    }
    require_length("capacities_newton", input.capacities_newton.len(), ports)?;
    require_length(
        "force_floors_newton",
        input.force_floors_newton.len(),
        ports,
    )?;
    require_length("multipliers", input.multipliers.len(), rows)?;
    for (index, (floor, capacity)) in input
        .force_floors_newton
        .iter()
        .zip(&input.capacities_newton)
        .enumerate()
    {
        if floor.is_neg() || capacity.is_neg() || floor > capacity {
            return Err(invalid(
                "force_floors_newton",
                format!("port {index} requires 0 <= floor <= capacity"),
            ));
        }
    }
    match &input.rhs {
        FarkasRhs::Fixed { rhs_newton } => require_length("rhs_newton", rhs_newton.len(), rows)?,
        FarkasRhs::Affine {
            parameter,
            offset,
            slope,
            domain,
        } => {
            require_length("rhs_affine.offset", offset.len(), rows)?;
            require_length("rhs_affine.slope", slope.len(), rows)?;
            let name = parameter.name.as_bytes();
            if name.is_empty()
                || name.len() > 64
                || !name[0].is_ascii_alphabetic()
                || !name
                    .iter()
                    .all(|byte| byte.is_ascii_alphanumeric() || *byte == b'_')
            {
                return Err(invalid(
                    "parameter.name",
                    "expected an ASCII letter followed by at most 63 ASCII letters, digits or underscores",
                ));
            }
            if domain.lower > domain.upper
                || (domain.lower == domain.upper && !(domain.lower_closed && domain.upper_closed))
            {
                return Err(invalid(
                    "domain",
                    "the rational interval is reversed or empty",
                ));
            }
        }
    }
    Ok(())
}

fn canonical(
    write: impl FnOnce(Value<'_>) -> Result<(), CanonError>,
) -> Result<CanonicalBytes, BundleError> {
    let mut writer = CanonWriter::new();
    write(writer.value()?)?;
    Ok(writer.finish()?)
}

fn write_ratio(value: Ratio, out: Value<'_>) -> Result<(), CanonError> {
    out.rational_slash(
        &CanonInt::from_i128(value.numer()),
        &CanonInt::from_u128(value.denom()),
    )
}

fn write_pair(value: Ratio, out: Value<'_>) -> Result<(), CanonError> {
    out.rational_pair(
        &CanonInt::from_i128(value.numer()),
        &CanonInt::from_u128(value.denom()),
    )
}

fn write_ratios(values: &[Ratio], out: Value<'_>) -> Result<(), CanonError> {
    out.array(|array| {
        for value in values {
            array.push(|entry| write_ratio(*value, entry))?;
        }
        Ok(())
    })
}

fn write_strings(values: &[&str], out: Value<'_>) -> Result<(), CanonError> {
    out.array(|array| {
        for value in values {
            array.push_str(value);
        }
        Ok(())
    })
}

fn write_ports(ports: &OrderedPorts, out: Value<'_>) -> Result<(), CanonError> {
    out.array(|array| {
        for port in ports.as_slice() {
            array.push_str(port.as_str());
        }
        Ok(())
    })
}

fn write_assumptions(authority: ForceAuthority, out: Value<'_>) -> Result<(), CanonError> {
    out.array(|array| {
        array.push(|value| {
            value.object(|object| {
                object.str("id", "authority")?;
                object.str("survives", "grow")?;
                object.str("value", authority.as_str())
            })
        })
    })
}

fn write_policy(authority: ForceAuthority, out: Value<'_>) -> Result<(), CanonError> {
    out.object(|object| {
        object.str("authority", authority.as_str())?;
        object.str("kind", "independent-box")?;
        object.str("randomization", "none")
    })
}

fn write_domain(rhs: &FarkasRhs, out: Value<'_>) -> Result<(), CanonError> {
    let (chart, lower, upper, lower_closed, upper_closed) = match rhs {
        FarkasRhs::Fixed { .. } => (FIXED_CHART, Ratio::zero(), Ratio::zero(), true, true),
        FarkasRhs::Affine { domain, .. } => (
            AFFINE_CHART,
            domain.lower,
            domain.upper,
            domain.lower_closed,
            domain.upper_closed,
        ),
    };
    out.object(|object| {
        object.str("chart", chart)?;
        object.object("cell", |cell| {
            cell.member("lo", |value| write_pair(lower, value))?;
            cell.member("hi", |value| write_pair(upper, value))?;
            cell.array("closed", |closed| {
                closed.push_bool(lower_closed);
                closed.push_bool(upper_closed);
                Ok(())
            })
        })
    })
}

/// Fields shared verbatim by the query statement and proof payload. There is no
/// second mutable statement that could drift from the system being serialized.
fn write_system_fields(
    input: &FarkasBundleInput,
    object: &mut Object<'_>,
) -> Result<(), CanonError> {
    object.str("schema", PAYLOAD_SCHEMA)?;
    object.member("ports_ordered", |value| {
        write_ports(&input.context.ports, value)
    })?;
    object.array("matrix", |matrix| {
        for row in &input.matrix {
            matrix.push(|value| write_ratios(row, value))?;
        }
        Ok(())
    })?;
    object.member("capacities_newton", |value| {
        write_ratios(&input.capacities_newton, value)
    })?;
    object.member("force_floors_newton", |value| {
        write_ratios(&input.force_floors_newton, value)
    })?;
    match &input.rhs {
        FarkasRhs::Fixed { rhs_newton } => {
            object.member("rhs_newton", |value| write_ratios(rhs_newton, value))
        }
        FarkasRhs::Affine {
            parameter,
            offset,
            slope,
            ..
        } => {
            object.str("profile", AFFINE_PROFILE)?;
            object.object("parameter", |out| {
                out.str("name", &parameter.name)?;
                out.str("unit", parameter.unit.as_str())
            })?;
            object.object("rhs_affine", |out| {
                out.member("offset", |value| write_ratios(offset, value))?;
                out.member("slope", |value| write_ratios(slope, value))
            })
        }
    }
}

fn write_query(input: &FarkasBundleInput, out: Value<'_>) -> Result<(), CanonError> {
    out.object(|query| {
        query.str("schema", "frob.mission.query/1")?;
        query.str("model", &input.context.model)?;
        query.member("assumptions", |value| {
            write_assumptions(input.context.authority, value)
        })?;
        query.member("domain", |value| write_domain(&input.rhs, value))?;
        query.member("policy_class", |value| {
            write_policy(input.context.authority, value)
        })?;
        query.member("quantifiers", |value| write_strings(QUANTIFIERS, value))?;
        query.object("statement", |object| write_system_fields(input, object))
    })
}

fn write_bundle(
    input: &FarkasBundleInput,
    query: &str,
    query_digest: Blake3,
    policy_digest: Blake3,
    merkle_root: &str,
    out: Value<'_>,
) -> Result<(), CanonError> {
    out.object(|bundle| {
        bundle.str("schema", "frob.cert/1")?;
        bundle.member("assumptions", |value| {
            write_assumptions(input.context.authority, value)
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
        bundle.object("checker", |checker| {
            checker.str("name", "frob-verify")?;
            checker.str("build", "0.0.1")
        })?;
        bundle.object("claim", |claim| {
            claim.str("kind", "family-exclusion")?;
            claim.str("class", input.context.class.as_str())?;
            claim.str("horizon", "static")?;
            claim.member("quantifiers", |value| write_strings(QUANTIFIERS, value))
        })?;
        bundle.object("definitions", |definitions| {
            definitions.str("units", "SI")?;
            definitions.str("frame", FRAME)?;
            definitions.array("clocks", |_| Ok(()))?;
            definitions.member("ports_ordered", |value| {
                write_ports(&input.context.ports, value)
            })
        })?;
        bundle.member("domain", |value| write_domain(&input.rhs, value))?;
        bundle.str("expected_verdict", "accept")?;
        bundle.object("lineage", |lineage| {
            lineage.array("alpha_spend", |_| Ok(()))?;
            lineage.str("merkle_root", merkle_root)
        })?;
        bundle.object("plant", |plant| {
            plant.str("model", &input.context.model)?;
            plant.str("policy_class", &policy_digest.to_hex())
        })?;
        bundle.object("proof", |proof| {
            proof.str("kind", "lp-farkas")?;
            proof.int53("version", 1)?;
            proof.object("payload", |payload| {
                write_system_fields(input, payload)?;
                payload.str("authority", input.context.authority.as_str())?;
                payload.member("multipliers", |value| {
                    write_ratios(&input.multipliers, value)
                })
            })?;
            proof.array("primitive_equations", |equations| {
                equations.push_str(match &input.rhs {
                    FarkasRhs::Fixed { .. } => "A*f = w",
                    FarkasRhs::Affine { .. } => "A*f = rhs_offset + rhs_slope*parameter",
                });
                equations.push_str(FORCE_BOX_EQUATION);
                Ok(())
            })
        })?;
        bundle.object("query", |query_object| {
            query_object.str("bytes", query)?;
            query_object.str("blake3", &query_digest.to_hex())
        })?;
        bundle.object("review", |review| review.bool("equations_reviewed", false))
    })
}

/// Write one candidate bundle and its exact query with deterministic plain BLAKE3
/// hashes. The bundle's single-leaf root is computed from the same typed input
/// with `lineage.merkle_root` empty, then the final bundle is written with that root.
///
/// Success means serialization succeeded. Call an independent auditor on
/// `bundle_bytes` and `query_bytes` before treating the candidate as evidence.
pub fn write_farkas_bundle(input: &FarkasBundleInput) -> Result<WrittenBundle, BundleError> {
    validate_input(input)?;
    let policy = canonical(|value| write_policy(input.context.authority, value))?;
    let policy_digest = hash_blob(policy.as_bytes());
    let query = canonical(|value| write_query(input, value))?;
    let query_digest = hash_blob(query.as_bytes());
    let preimage = canonical(|value| {
        write_bundle(
            input,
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
