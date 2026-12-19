//! `.ftask` schema (`frob.task/1`), parser, canonical JSON encoder, and
//! content-addressed [`TaskId`] derivation (`N24a-02`, `BD-122`, `RCB-07D`).

use std::fmt;

use frob_core::canon::{CanonError, Canonical, Value as CanonValue, to_canonical};
use frob_core::id::hash_blob;
use frob_core::registry::toml::{self, Table};

use crate::verdict::TaskId;

/// Registered schema tag for `.ftask` files (`registries/formats.toml`).
pub const FTASK_SCHEMA: &str = "frob.task/1";

/// Rational clock specification (`num / den` Hz, strictly positive, `ADR-ARENA-06`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct RationalClockHz {
    pub num: u64,
    pub den: u64,
}

impl RationalClockHz {
    /// Construct a validated positive rational clock in Hertz.
    pub fn new(num: u64, den: u64) -> Result<Self, TaskParseError> {
        if num == 0 || den == 0 {
            return Err(TaskParseError::NonPositiveClock { num, den });
        }
        Ok(Self { num, den })
    }
}

/// One declared requirement clause inside an `.ftask` specification.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TaskRequirementSpec {
    pub name: String,
    pub channel: String,
    pub comparator: String,
    pub threshold_str: String,
    pub scale_str: String,
    pub window_ticks: u64,
}

/// Canonical parsed `.ftask` document (`frob.task/1`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TaskSpec {
    pub schema: String,
    pub name: String,
    pub robot_family: String,
    pub clock_hz: RationalClockHz,
    pub horizon_ticks: u64,
    pub requirements: Vec<TaskRequirementSpec>,
}

/// Deterministic parsing and validation errors for `.ftask` (`D0`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TaskParseError {
    Toml(String),
    WrongSchema { observed: String },
    MissingField(&'static str),
    InvalidField { field: &'static str, detail: String },
    NonPositiveClock { num: u64, den: u64 },
    EmptyRequirements,
    ZeroHorizon,
}

impl fmt::Display for TaskParseError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Toml(msg) => write!(f, "TOML parse error in .ftask: {msg}"),
            Self::WrongSchema { observed } => {
                write!(f, "expected schema `{FTASK_SCHEMA}`, got `{observed}`")
            }
            Self::MissingField(field) => write!(f, "missing required .ftask field `{field}`"),
            Self::InvalidField { field, detail } => {
                write!(f, "invalid .ftask field `{field}`: {detail}")
            }
            Self::NonPositiveClock { num, den } => {
                write!(f, "clock_hz must be strictly positive (got {num}/{den})")
            }
            Self::EmptyRequirements => f.write_str(".ftask must declare at least one requirement"),
            Self::ZeroHorizon => f.write_str(".ftask horizon_ticks must be > 0"),
        }
    }
}

impl std::error::Error for TaskParseError {}

fn req_str(tbl: &Table, key: &'static str) -> Result<String, TaskParseError> {
    let val = tbl.get(key).ok_or(TaskParseError::MissingField(key))?;
    let s = val.as_str().ok_or(TaskParseError::InvalidField {
        field: key,
        detail: "expected string".to_owned(),
    })?;
    if s.trim().is_empty() {
        return Err(TaskParseError::InvalidField {
            field: key,
            detail: "must be non-empty".to_owned(),
        });
    }
    Ok(s.to_owned())
}

const MAX_INT53_U64: u64 = (1u64 << 53) - 1;

fn req_u64(tbl: &Table, key: &'static str) -> Result<u64, TaskParseError> {
    let val = tbl.get(key).ok_or(TaskParseError::MissingField(key))?;
    let i = val.as_int().ok_or(TaskParseError::InvalidField {
        field: key,
        detail: "expected integer".to_owned(),
    })?;
    let u = u64::try_from(i).map_err(|_| TaskParseError::InvalidField {
        field: key,
        detail: "must be non-negative".to_owned(),
    })?;
    if u > MAX_INT53_U64 {
        return Err(TaskParseError::InvalidField {
            field: key,
            detail: format!("exceeds int53 ceiling {MAX_INT53_U64}"),
        });
    }
    Ok(u)
}

impl TaskSpec {
    /// Parse and validate an `.ftask` TOML document deterministically (`D0`).
    pub fn parse_toml(input: &str) -> Result<Self, TaskParseError> {
        let root =
            toml::parse(input.as_bytes()).map_err(|e| TaskParseError::Toml(e.to_string()))?;
        let schema = req_str(&root, "schema")?;
        if schema != FTASK_SCHEMA {
            return Err(TaskParseError::WrongSchema { observed: schema });
        }
        let name = req_str(&root, "name")?;
        let robot_family = req_str(&root, "robot_family")?;
        let clock_num = req_u64(&root, "clock_num_hz")?;
        let clock_den = req_u64(&root, "clock_den_hz")?;
        let clock_hz = RationalClockHz::new(clock_num, clock_den)?;
        let horizon_ticks = req_u64(&root, "horizon_ticks")?;
        if horizon_ticks == 0 {
            return Err(TaskParseError::ZeroHorizon);
        }

        let req_val = root
            .get("requirement")
            .ok_or(TaskParseError::EmptyRequirements)?;
        let req_arr = req_val.as_array().ok_or(TaskParseError::InvalidField {
            field: "requirement",
            detail: "expected array of tables".to_owned(),
        })?;
        if req_arr.is_empty() {
            return Err(TaskParseError::EmptyRequirements);
        }

        let mut requirements = Vec::with_capacity(req_arr.len());
        for entry in req_arr {
            let tbl = entry.value.as_table().ok_or(TaskParseError::InvalidField {
                field: "requirement",
                detail: "element must be a table".to_owned(),
            })?;
            let r_name = req_str(tbl, "name")?;
            let channel = req_str(tbl, "channel")?;
            let comparator = req_str(tbl, "comparator")?;
            let threshold_str = req_str(tbl, "threshold")?;
            let scale_str = req_str(tbl, "scale")?;
            let window_ticks = req_u64(tbl, "window_ticks")?;
            if window_ticks == 0 || window_ticks > horizon_ticks {
                return Err(TaskParseError::InvalidField {
                    field: "window_ticks",
                    detail: format!("must be in 1..={horizon_ticks}"),
                });
            }
            requirements.push(TaskRequirementSpec {
                name: r_name,
                channel,
                comparator,
                threshold_str,
                scale_str,
                window_ticks,
            });
        }

        Ok(Self {
            schema,
            name,
            robot_family,
            clock_hz,
            horizon_ticks,
            requirements,
        })
    }

    /// Encode canonical JSON bytes and derive the content-addressed [`TaskId`].
    pub fn canonical_bytes(&self) -> Result<Vec<u8>, CanonError> {
        to_canonical(self).map(|cb| cb.as_bytes().to_vec())
    }

    /// Derive the deterministic content-addressed [`TaskId`] (`t:<64 hex>`).
    pub fn task_id(&self) -> Result<TaskId, CanonError> {
        let bytes = self.canonical_bytes()?;
        Ok(TaskId::from_digest(hash_blob(&bytes)))
    }
}

fn checked_int53(v: u64) -> Result<i64, CanonError> {
    if v > MAX_INT53_U64 {
        return Err(CanonError::Int53OutOfRange {
            value: i64::try_from(v).unwrap_or(i64::MAX),
        });
    }
    i64::try_from(v).map_err(|_| CanonError::Int53OutOfRange { value: i64::MAX })
}

impl Canonical for TaskSpec {
    fn write(&self, v: CanonValue<'_>) -> Result<(), CanonError> {
        let clock_num = checked_int53(self.clock_hz.num)?;
        let clock_den = checked_int53(self.clock_hz.den)?;
        let horizon = checked_int53(self.horizon_ticks)?;
        v.object(|o| {
            o.str("schema", &self.schema)?;
            o.str("name", &self.name)?;
            o.str("robot_family", &self.robot_family)?;
            o.int53("clock_num_hz", clock_num)?;
            o.int53("clock_den_hz", clock_den)?;
            o.int53("horizon_ticks", horizon)?;
            o.array("requirements", |a| {
                for req in &self.requirements {
                    let window = checked_int53(req.window_ticks)?;
                    a.push_object(|ro| {
                        ro.str("name", &req.name)?;
                        ro.str("channel", &req.channel)?;
                        ro.str("comparator", &req.comparator)?;
                        ro.str("threshold", &req.threshold_str)?;
                        ro.str("scale", &req.scale_str)?;
                        ro.int53("window_ticks", window)
                    })?;
                }
                Ok(())
            })
        })
    }
}
