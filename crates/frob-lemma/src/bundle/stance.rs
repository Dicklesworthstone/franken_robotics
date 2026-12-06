//! Independent writer for the admitted fixed-stance `lp-primal` profile.
//!
//! The writer preserves supplied witnesses, including false ones, for the
//! independent auditor to decide. It never constructs or checks allocations and
//! returns no audited evidence. The runnable example separately constructs exact
//! rectangular-stance candidates; production proof search belongs to frob-mission.
//! The profile fixes independent normal forces, an adjustable multilinear law,
//! observed load moments, and one fixed geometry; it accepts no omitted metadata
//! from a general proof object or mission answer.

use std::fmt;

use frob_core::auth::NoAuthorization;
use frob_core::canon::{CanonError, CanonInt, CanonWriter, Object, Value};
use frob_core::evidence::EvidenceClass;
use frob_core::id::{Blake3, CanonicalBytes, hash_blob};
use frob_core::proof::{OrderedPorts, Ratio};

use super::mission::{ForceAuthority, WrittenBundle};

const PAYLOAD_SCHEMA: &str = "frob.cert.payload.lp-primal/1";
const DOMAIN_CHART: &str = "fixed stance design";
const FRAME: &str = "footprint centre, +z up";
const CONVEXITY: &str = "affine-command-constraints-on-load-box";
const MAX_PORTS: usize = 64;
const MAX_PORT_BYTES: usize = 256;
const MAX_MODEL_BYTES: usize = 4096;
const OBSERVATIONS: &[&str] = &["P_x", "P_y"];
const QUANTIFIERS: &[&str] = &[
    "exists_causal_policy_per_design",
    "forall_admitted_worlds",
    "forall_admitted_executions",
];
const PRIMITIVE_EQUATIONS: &[&str] = &[
    "sum f = W",
    "sum x·f = P_x",
    "sum y·f = P_y",
    "force_floor <= f <= capacity",
];

/// Explicit identity, ordered force ports, authority and requested candidate class.
/// The caller must already account for the evidence class of the input model.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StanceContext {
    pub model: String,
    pub ports: OrderedPorts,
    pub authority: ForceAuthority,
    pub class: EvidenceClass,
}

/// Closed ranges of horizontal first moments, in newton-metres. Each range must
/// have positive width. The two moments are observed before force allocation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LoadBox {
    pub px: [Ratio; 2],
    pub py: [Ratio; 2],
}

/// One load corner and its candidate force allocation. First moment and torque
/// remain distinct fields; the writer does not correct a wrong supplied torque.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StanceVertex {
    pub first_moment: [Ratio; 2],
    pub support_torque: [Ratio; 3],
    pub forces_newton: Vec<Ratio>,
}

/// Complete mathematical input to the fixed-stance `lp-primal` writer.
///
/// Coordinates use metres; forces and weight use newtons; moments use N*m. All
/// vectors follow `context.ports`. The four supplied corner allocations define
/// the adjustable multilinear law over `load_box`; their truth is independently
/// checked by `frob-verify` after serialization.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StanceBundleInput {
    pub context: StanceContext,
    pub coordinates_m: Vec<[Ratio; 2]>,
    pub capacities_newton: Vec<Ratio>,
    pub force_floors_newton: Vec<Ratio>,
    pub weight_newton: Ratio,
    pub load_box: LoadBox,
    pub vertices: [StanceVertex; 4],
}

/// Representation or canonical-writing failure, never a witness verdict.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StanceError {
    InvalidInput { field: &'static str, detail: String },
    Canonical(CanonError),
}

impl fmt::Display for StanceError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidInput { field, detail } => write!(f, "invalid {field}: {detail}"),
            Self::Canonical(error) => write!(f, "cannot write canonical bundle: {error}"),
        }
    }
}

impl std::error::Error for StanceError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Canonical(error) => Some(error),
            _ => None,
        }
    }
}

impl From<CanonError> for StanceError {
    fn from(error: CanonError) -> Self {
        Self::Canonical(error)
    }
}

fn invalid(field: &'static str, detail: impl Into<String>) -> StanceError {
    StanceError::InvalidInput {
        field,
        detail: detail.into(),
    }
}

fn validate_context(context: &StanceContext) -> Result<(), StanceError> {
    if context.model.trim().is_empty() || context.model.len() > MAX_MODEL_BYTES {
        return Err(invalid(
            "context.model",
            "expected 1 through 4096 UTF-8 bytes",
        ));
    }
    if context.class > EvidenceClass::Certified {
        return Err(invalid(
            "context.class",
            "lp-primal supports at most Certified",
        ));
    }
    if context.ports.is_empty() || context.ports.len() > MAX_PORTS {
        return Err(invalid(
            "context.ports",
            "expected 1 through 64 ordered ports",
        ));
    }
    if context
        .ports
        .as_slice()
        .iter()
        .any(|port| port.as_str().len() > MAX_PORT_BYTES)
    {
        return Err(invalid(
            "context.ports",
            "each port must fit in 256 UTF-8 bytes",
        ));
    }
    Ok(())
}

fn validate_system(
    context: &StanceContext,
    capacities: &[Ratio],
    floors: &[Ratio],
    weight: Ratio,
    load_box: &LoadBox,
) -> Result<(), StanceError> {
    validate_context(context)?;
    let n = context.ports.len();
    if capacities.len() != n || floors.len() != n {
        return Err(invalid(
            "force_bounds",
            "one capacity and floor per ordered port required",
        ));
    }
    if floors
        .iter()
        .zip(capacities)
        .any(|(floor, cap)| floor.is_neg() || floor > cap)
    {
        return Err(invalid(
            "force_bounds",
            "every port requires 0 <= floor <= capacity",
        ));
    }
    if weight <= Ratio::zero() {
        return Err(invalid("weight_newton", "weight must be strictly positive"));
    }
    if load_box.px[0] >= load_box.px[1] || load_box.py[0] >= load_box.py[1] {
        return Err(invalid(
            "load_box",
            "both moment ranges must have positive width",
        ));
    }
    Ok(())
}

fn validate_bundle(input: &StanceBundleInput) -> Result<(), StanceError> {
    validate_system(
        &input.context,
        &input.capacities_newton,
        &input.force_floors_newton,
        input.weight_newton,
        &input.load_box,
    )?;
    let n = input.context.ports.len();
    if input.coordinates_m.len() != n {
        return Err(invalid(
            "coordinates_m",
            "one coordinate pair per ordered port required",
        ));
    }
    if input
        .vertices
        .iter()
        .any(|vertex| vertex.forces_newton.len() != n)
    {
        return Err(invalid(
            "vertices",
            "every vertex requires one force per ordered port",
        ));
    }
    Ok(())
}

fn canonical(
    write: impl FnOnce(Value<'_>) -> Result<(), CanonError>,
) -> Result<CanonicalBytes, StanceError> {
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

fn write_box(load_box: &LoadBox, out: Value<'_>) -> Result<(), CanonError> {
    out.object(|object| {
        object.member("P_x", |value| write_ratios(&load_box.px, value))?;
        object.member("P_y", |value| write_ratios(&load_box.py, value))
    })
}

fn write_domain(out: Value<'_>) -> Result<(), CanonError> {
    out.object(|object| {
        object.str("chart", DOMAIN_CHART)?;
        object.object("cell", |cell| {
            cell.member("lo", |value| {
                value.rational_pair(&CanonInt::zero(), &CanonInt::one())
            })?;
            cell.member("hi", |value| {
                value.rational_pair(&CanonInt::zero(), &CanonInt::one())
            })?;
            cell.array("closed", |array| {
                array.push_bool(true);
                array.push_bool(true);
                Ok(())
            })
        })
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
        object.str("kind", "causal")?;
        object.str("law", "adjustable")?;
        object.str("randomization", "none")
    })
}

/// Mathematical statement shared field by field by query and payload.
fn write_system(input: &StanceBundleInput, object: &mut Object<'_>) -> Result<(), CanonError> {
    object.str("schema", PAYLOAD_SCHEMA)?;
    object.member("ports_ordered", |value| {
        write_ports(&input.context.ports, value)
    })?;
    object.array("coordinates_m", |array| {
        for point in &input.coordinates_m {
            array.push(|value| write_ratios(point, value))?;
        }
        Ok(())
    })?;
    object.member("capacities_newton", |value| {
        write_ratios(&input.capacities_newton, value)
    })?;
    object.member("force_floors_newton", |value| {
        write_ratios(&input.force_floors_newton, value)
    })?;
    object.member("weight_newton", |value| {
        write_ratio(input.weight_newton, value)
    })?;
    object.member("load_box", |value| write_box(&input.load_box, value))
}

fn write_typed(quantity: &str, values: &[Ratio], out: Value<'_>) -> Result<(), CanonError> {
    out.object(|object| {
        object.str("quantity", quantity)?;
        object.str("frame", FRAME)?;
        object.str("origin", "footprint centre")?;
        object.str("sign", "+z up right-hand")?;
        object.str("unit", "N*m")?;
        object.member("value", |value| write_ratios(values, value))
    })
}

fn write_payload(input: &StanceBundleInput, object: &mut Object<'_>) -> Result<(), CanonError> {
    write_system(input, object)?;
    object.str("authority", input.context.authority.as_str())?;
    object.str("law_class", "adjustable")?;
    object.member("observed_before_decision", |value| {
        write_strings(OBSERVATIONS, value)
    })?;
    object.object("law", |law| {
        law.str("kind", "multilinear-vertex")?;
        law.str("convexity", CONVEXITY)?;
        law.member("arguments", |value| write_strings(OBSERVATIONS, value))?;
        law.member("box", |value| write_box(&input.load_box, value))
    })?;
    object.array("vertices", |array| {
        for vertex in &input.vertices {
            array.push(|value| {
                value.object(|entry| {
                    entry.member("first_moment", |value| {
                        write_typed("first-moment", &vertex.first_moment, value)
                    })?;
                    entry.member("torque", |value| {
                        write_typed("torque", &vertex.support_torque, value)
                    })?;
                    entry.member("forces_newton", |value| {
                        write_ratios(&vertex.forces_newton, value)
                    })
                })
            })?;
        }
        Ok(())
    })
}

fn write_query(input: &StanceBundleInput, out: Value<'_>) -> Result<(), CanonError> {
    out.object(|query| {
        query.str("schema", "frob.mission.query/1")?;
        query.str("model", &input.context.model)?;
        query.member("assumptions", |value| {
            write_assumptions(input.context.authority, value)
        })?;
        query.member("domain", write_domain)?;
        query.member("policy_class", |value| {
            write_policy(input.context.authority, value)
        })?;
        query.member("quantifiers", |value| write_strings(QUANTIFIERS, value))?;
        query.object("statement", |object| write_system(input, object))?;
        query.object("observation_contract", |observation| {
            observation.str("clock", "static")?;
            observation.member("observed_before_decision", |value| {
                write_strings(OBSERVATIONS, value)
            })
        })
    })
}

fn write_bundle(
    input: &StanceBundleInput,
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
            claim.str("horizon", "static")?;
            claim.member("quantifiers", |value| write_strings(QUANTIFIERS, value))
        })?;
        bundle.object("query", |query_object| {
            query_object.str("bytes", query)?;
            query_object.str("blake3", &query_digest.to_hex())
        })?;
        bundle.object("definitions", |definitions| {
            definitions.str("units", "SI")?;
            definitions.str("frame", FRAME)?;
            definitions.array("clocks", |_| Ok(()))?;
            definitions.member("ports_ordered", |value| {
                write_ports(&input.context.ports, value)
            })
        })?;
        bundle.member("assumptions", |value| {
            write_assumptions(input.context.authority, value)
        })?;
        bundle.object("plant", |plant| {
            plant.str("model", &input.context.model)?;
            plant.str("policy_class", &policy_digest.to_hex())
        })?;
        bundle.member("domain", write_domain)?;
        bundle.object("proof", |proof| {
            proof.str("kind", "lp-primal")?;
            proof.int53("version", 1)?;
            proof.member("primitive_equations", |value| {
                write_strings(PRIMITIVE_EQUATIONS, value)
            })?;
            proof.object("payload", |payload| write_payload(input, payload))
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

/// Serialize a candidate fixed-stance inclusion and its matching query.
///
/// Success establishes representation only. Mathematical failures in supplied
/// forces, corner coverage, or torque values remain for the independent auditor
/// to reject. The writer never calls the constructive allocator or an auditor.
pub fn write_stance_bundle(input: &StanceBundleInput) -> Result<WrittenBundle, StanceError> {
    validate_bundle(input)?;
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
