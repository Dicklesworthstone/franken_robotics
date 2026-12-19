//! `.fmission` schema (`frob.mission/1`), parser, and canonical form sharing the
//! Arena requirement grammar (`OPEN-WS-4`, `BD-126`, `RCB-07D`).

use std::fmt;

use frob_core::canon::{CanonError, Canonical, Value as CanonValue, to_canonical};
use frob_core::id::{Blake3, hash_blob};
use frob_core::registry::toml::{self, Table};

/// Registered schema tag for `.fmission` files (`registries/formats.toml`).
pub const FMISSION_SCHEMA: &str = "frob.mission/1";

/// Quantifier kind over the world/parameter domain (`§25`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum QuantifierKind {
    ForAllWorlds,
    ExistsPolicy,
    ChanceConstrained,
}

impl QuantifierKind {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::ForAllWorlds => "forall-worlds",
            Self::ExistsPolicy => "exists-policy",
            Self::ChanceConstrained => "chance-constrained",
        }
    }

    pub fn parse(s: &str) -> Result<Self, MissionParseError> {
        match s {
            "forall-worlds" => Ok(Self::ForAllWorlds),
            "exists-policy" => Ok(Self::ExistsPolicy),
            "chance-constrained" => Ok(Self::ChanceConstrained),
            other => Err(MissionParseError::InvalidField {
                field: "quantifier",
                detail: format!("unknown quantifier `{other}`"),
            }),
        }
    }
}

/// Canonical parsed `.fmission` specification (`frob.mission/1`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MissionSpec {
    pub schema: String,
    pub name: String,
    pub quantifier: QuantifierKind,
    pub world_family: String,
    pub acceptance_task: String,
    pub max_wall_ms: u64,
}

/// Deterministic parsing errors for `.fmission` (`D0`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MissionParseError {
    Toml(String),
    WrongSchema { observed: String },
    MissingField(&'static str),
    InvalidField { field: &'static str, detail: String },
}

impl fmt::Display for MissionParseError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Toml(msg) => write!(f, "TOML parse error in .fmission: {msg}"),
            Self::WrongSchema { observed } => {
                write!(f, "expected schema `{FMISSION_SCHEMA}`, got `{observed}`")
            }
            Self::MissingField(field) => write!(f, "missing required .fmission field `{field}`"),
            Self::InvalidField { field, detail } => {
                write!(f, "invalid .fmission field `{field}`: {detail}")
            }
        }
    }
}

impl std::error::Error for MissionParseError {}

fn req_str(tbl: &Table, key: &'static str) -> Result<String, MissionParseError> {
    let val = tbl.get(key).ok_or(MissionParseError::MissingField(key))?;
    let s = val.as_str().ok_or(MissionParseError::InvalidField {
        field: key,
        detail: "expected string".to_owned(),
    })?;
    if s.trim().is_empty() {
        return Err(MissionParseError::InvalidField {
            field: key,
            detail: "must be non-empty".to_owned(),
        });
    }
    Ok(s.to_owned())
}

impl MissionSpec {
    /// Parse and validate an `.fmission` TOML specification deterministically (`D0`).
    pub fn parse_toml(input: &str) -> Result<Self, MissionParseError> {
        let root =
            toml::parse(input.as_bytes()).map_err(|e| MissionParseError::Toml(e.to_string()))?;
        let schema = req_str(&root, "schema")?;
        if schema != FMISSION_SCHEMA {
            return Err(MissionParseError::WrongSchema { observed: schema });
        }
        let name = req_str(&root, "name")?;
        let quantifier = QuantifierKind::parse(&req_str(&root, "quantifier")?)?;
        let world_family = req_str(&root, "world_family")?;
        let acceptance_task = req_str(&root, "acceptance_task")?;
        let max_wall_ms_raw = root
            .get("max_wall_ms")
            .ok_or(MissionParseError::MissingField("max_wall_ms"))?
            .as_int()
            .ok_or(MissionParseError::InvalidField {
                field: "max_wall_ms",
                detail: "expected integer".to_owned(),
            })?;
        const MAX_INT53_U64: u64 = (1u64 << 53) - 1;

        let max_wall_ms =
            u64::try_from(max_wall_ms_raw).map_err(|_| MissionParseError::InvalidField {
                field: "max_wall_ms",
                detail: "must be > 0".to_owned(),
            })?;
        if max_wall_ms == 0 || max_wall_ms > MAX_INT53_U64 {
            return Err(MissionParseError::InvalidField {
                field: "max_wall_ms",
                detail: format!("must be in 1..={MAX_INT53_U64}"),
            });
        }
        Ok(Self {
            schema,
            name,
            quantifier,
            world_family,
            acceptance_task,
            max_wall_ms,
        })
    }

    /// Encode canonical JSON bytes.
    pub fn canonical_bytes(&self) -> Result<Vec<u8>, CanonError> {
        to_canonical(self).map(|cb| cb.as_bytes().to_vec())
    }

    /// Compute the canonical BLAKE3 digest of this `.fmission` spec.
    pub fn digest(&self) -> Result<Blake3, CanonError> {
        let bytes = self.canonical_bytes()?;
        Ok(hash_blob(&bytes))
    }
}

impl Canonical for MissionSpec {
    fn write(&self, v: CanonValue<'_>) -> Result<(), CanonError> {
        if self.max_wall_ms > (1u64 << 53) - 1 {
            return Err(CanonError::Int53OutOfRange {
                value: i64::try_from(self.max_wall_ms).unwrap_or(i64::MAX),
            });
        }
        let max_wall_ms = i64::try_from(self.max_wall_ms)
            .map_err(|_| CanonError::Int53OutOfRange { value: i64::MAX })?;
        v.object(|o| {
            o.str("schema", &self.schema)?;
            o.str("name", &self.name)?;
            o.str("quantifier", self.quantifier.as_str())?;
            o.str("world_family", &self.world_family)?;
            o.str("acceptance_task", &self.acceptance_task)?;
            o.int53("max_wall_ms", max_wall_ms)
        })
    }
}
