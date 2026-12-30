//! Actuator, battery, and transmission cards (`.fcard`): schema, per-field provenance,
//! canonical bytes, passivity checks, and catalog parser (`BD-069`, `ADR-SINEW-01`, `RCB-07A`).
//!
//! Enforces `ADR-SINEW-01`: zero hardcoded motor/battery physical constants in Rust source;
//! every physical value enters from an authored `.fcard` document or caller-supplied card.

pub mod run;

use std::fmt;

use frob_core::canon::{CanonError, Canonical, Value as CanonValue, to_canonical};
use frob_core::id::{Blake3, hash_blob};
use frob_core::qty::{
    AngularStiffness, Current, HeatCapacity, Inductance, MomentOfInertia, Ratio, Resistance,
    Temperature, ThermalResistance, TorqueConstant, Voltage,
};
use frob_core::registry::toml::{self, Table};

/// Registered `.fcard` schema tag.
pub const FCARD_SCHEMA: &str = "frob.card/1";

/// Result flag emitted on L3 runs that bind a card declaring series/belt/cable compliance
/// while the compliant element (`N15b-18`) is absent from the build (`KILL-SINEW-SEA`,
/// `N15b-19` Round-4 Lead Ruling Note #1).
pub const COMPLIANCE_NOT_MODELLED_FLAG: &str = "compliance not modelled";

/// Provenance tag attached to each actuator card field.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum FieldProvenance {
    Datasheet,
    BenchMeasured,
    Derived,
}

impl FieldProvenance {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Datasheet => "datasheet",
            Self::BenchMeasured => "bench-measured",
            Self::Derived => "derived",
        }
    }
}

/// Typed electromechanical & thermal actuator card (`BD-069`).
#[derive(Debug, Clone, PartialEq)]
pub struct ActuatorCard {
    pub schema: String,
    pub card_id: String,
    pub provenance: FieldProvenance,
    pub torque_constant: TorqueConstant,
    pub phase_resistance: Resistance,
    pub phase_inductance: Inductance,
    pub rotor_inertia: MomentOfInertia,
    pub gear_ratio: Ratio,
    pub efficiency: Ratio,
    pub max_phase_current: Current,
    pub max_bus_voltage: Voltage,
    pub heat_capacity: HeatCapacity,
    pub thermal_resistance: ThermalResistance,
    pub max_winding_temp: Temperature,
    /// Optional descriptive series/belt/cable torsional stiffness admitted from the start
    /// (`BD-069` / `N15b-19` Round-4 Lead Ruling Note #1). When `Some`, any L3 result built
    /// without the compliant element (`N15b-18`) carries [`COMPLIANCE_NOT_MODELLED_FLAG`].
    pub series_stiffness: Option<AngularStiffness>,
}

/// Deterministic `.fcard` validation & passivity errors.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CardError {
    Toml(String),
    WrongSchema { observed: String },
    MissingField(&'static str),
    InvalidField { field: &'static str, detail: String },
    PassivityViolation(&'static str),
}

impl fmt::Display for CardError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Toml(msg) => write!(f, ".fcard TOML error: {msg}"),
            Self::WrongSchema { observed } => {
                write!(f, "expected schema `{FCARD_SCHEMA}`, got `{observed}`")
            }
            Self::MissingField(k) => write!(f, "missing required .fcard field `{k}`"),
            Self::InvalidField { field, detail } => {
                write!(f, "invalid .fcard field `{field}`: {detail}")
            }
            Self::PassivityViolation(msg) => write!(f, "actuator card passivity violation: {msg}"),
        }
    }
}

impl std::error::Error for CardError {}

fn req_str(tbl: &Table, key: &'static str) -> Result<String, CardError> {
    let v = tbl.get(key).ok_or(CardError::MissingField(key))?;
    let s = v.as_str().ok_or(CardError::InvalidField {
        field: key,
        detail: "expected string".to_owned(),
    })?;
    if s.trim().is_empty() {
        return Err(CardError::InvalidField {
            field: key,
            detail: "must be non-empty".to_owned(),
        });
    }
    Ok(s.to_owned())
}

fn req_decimal_str(tbl: &Table, key: &'static str) -> Result<f64, CardError> {
    let raw = req_str(tbl, key)?;
    let val = raw.parse::<f64>().map_err(|_| CardError::InvalidField {
        field: key,
        detail: format!("invalid numeric string `{raw}`"),
    })?;
    if !val.is_finite() {
        return Err(CardError::InvalidField {
            field: key,
            detail: "non-finite value".to_owned(),
        });
    }
    Ok(val)
}

fn opt_decimal_str(tbl: &Table, key: &'static str) -> Result<Option<f64>, CardError> {
    let Some(v) = tbl.get(key) else {
        return Ok(None);
    };
    let s = v.as_str().ok_or(CardError::InvalidField {
        field: key,
        detail: "expected string".to_owned(),
    })?;
    if s.trim().is_empty() {
        return Err(CardError::InvalidField {
            field: key,
            detail: "must be non-empty".to_owned(),
        });
    }
    let val = s.parse::<f64>().map_err(|_| CardError::InvalidField {
        field: key,
        detail: format!("invalid numeric string `{s}`"),
    })?;
    if !val.is_finite() {
        return Err(CardError::InvalidField {
            field: key,
            detail: "non-finite value".to_owned(),
        });
    }
    Ok(Some(val))
}

impl ActuatorCard {
    /// Parse an `.fcard` TOML card (numeric fields encoded as exact decimal strings per D0)
    /// and verify structural passivity invariants (`PO-SINEW-01`).
    pub fn parse_toml(input: &str) -> Result<Self, CardError> {
        let root = toml::parse(input.as_bytes()).map_err(|e| CardError::Toml(e.to_string()))?;
        let schema = req_str(&root, "schema")?;
        if schema != FCARD_SCHEMA {
            return Err(CardError::WrongSchema { observed: schema });
        }
        let card_id = req_str(&root, "card_id")?;
        let prov_str = req_str(&root, "provenance")?;
        let provenance = match prov_str.as_str() {
            "datasheet" => FieldProvenance::Datasheet,
            "bench-measured" => FieldProvenance::BenchMeasured,
            "derived" => FieldProvenance::Derived,
            other => {
                return Err(CardError::InvalidField {
                    field: "provenance",
                    detail: format!("unknown provenance `{other}`"),
                });
            }
        };

        let series_stiffness = match (
            opt_decimal_str(&root, "series_stiffness_nm_per_rad")?,
            opt_decimal_str(&root, "series_stiffness")?,
        ) {
            (Some(_), Some(_)) => {
                return Err(CardError::InvalidField {
                    field: "series_stiffness",
                    detail:
                        "specify at most one of `series_stiffness_nm_per_rad` or `series_stiffness`"
                            .to_owned(),
                });
            }
            (Some(k), None) | (None, Some(k)) => Some(AngularStiffness::new(k)),
            (None, None) => None,
        };

        let card = Self {
            schema,
            card_id,
            provenance,
            torque_constant: TorqueConstant::new(req_decimal_str(
                &root,
                "torque_constant_nm_per_a",
            )?),
            phase_resistance: Resistance::new(req_decimal_str(&root, "phase_resistance_ohm")?),
            phase_inductance: Inductance::new(req_decimal_str(&root, "phase_inductance_h")?),
            rotor_inertia: MomentOfInertia::new(req_decimal_str(&root, "rotor_inertia_kg_m2")?),
            gear_ratio: Ratio::new(req_decimal_str(&root, "gear_ratio")?),
            efficiency: Ratio::new(req_decimal_str(&root, "efficiency")?),
            max_phase_current: Current::new(req_decimal_str(&root, "max_phase_current_a")?),
            max_bus_voltage: Voltage::new(req_decimal_str(&root, "max_bus_voltage_v")?),
            heat_capacity: HeatCapacity::new(req_decimal_str(&root, "heat_capacity_j_per_k")?),
            thermal_resistance: ThermalResistance::new(req_decimal_str(
                &root,
                "thermal_resistance_k_per_w",
            )?),
            max_winding_temp: Temperature::new(req_decimal_str(&root, "max_winding_temp_k")?),
            series_stiffness,
        };
        card.check_passivity()?;
        Ok(card)
    }

    /// Verify structural passivity: strictly positive finite resistance, inertia, ratio,
    /// thermal parameters, max temperature, non-negative finite inductance, and efficiency in `(0, 1]`.
    pub fn check_passivity(&self) -> Result<(), CardError> {
        let kt = self.torque_constant.value();
        if !kt.is_finite() || kt <= 0.0 {
            return Err(CardError::PassivityViolation("torque_constant must be > 0"));
        }
        let r = self.phase_resistance.value();
        if !r.is_finite() || r <= 0.0 {
            return Err(CardError::PassivityViolation(
                "phase_resistance must be > 0",
            ));
        }
        let l = self.phase_inductance.value();
        if !l.is_finite() || l < 0.0 {
            return Err(CardError::PassivityViolation(
                "phase_inductance must be >= 0",
            ));
        }
        let j = self.rotor_inertia.value();
        if !j.is_finite() || j <= 0.0 {
            return Err(CardError::PassivityViolation("rotor_inertia must be > 0"));
        }
        let n = self.gear_ratio.value();
        if !n.is_finite() || n <= 0.0 {
            return Err(CardError::PassivityViolation("gear_ratio must be > 0"));
        }
        let eta = self.efficiency.value();
        if !eta.is_finite() || eta <= 0.0 || eta > 1.0 {
            return Err(CardError::PassivityViolation(
                "efficiency must lie in (0, 1]",
            ));
        }
        let i_max = self.max_phase_current.value();
        let v_max = self.max_bus_voltage.value();
        if !i_max.is_finite() || i_max <= 0.0 || !v_max.is_finite() || v_max <= 0.0 {
            return Err(CardError::PassivityViolation(
                "current and voltage limits must be > 0",
            ));
        }
        let c_th = self.heat_capacity.value();
        let r_th = self.thermal_resistance.value();
        if !c_th.is_finite() || c_th <= 0.0 || !r_th.is_finite() || r_th <= 0.0 {
            return Err(CardError::PassivityViolation(
                "thermal heat capacity and resistance must be > 0",
            ));
        }
        let t_max = self.max_winding_temp.value();
        if !t_max.is_finite() || t_max <= 0.0 {
            return Err(CardError::PassivityViolation(
                "max_winding_temp must be finite and > 0",
            ));
        }
        if let Some(k) = self.series_stiffness {
            let kv = k.value();
            if !kv.is_finite() || kv <= 0.0 {
                return Err(CardError::PassivityViolation(
                    "series_stiffness must be finite and > 0",
                ));
            }
        }
        Ok(())
    }

    /// True when this `.fcard` declares a descriptive series/belt/cable compliance stiffness.
    #[must_use]
    pub const fn declares_compliance(&self) -> bool {
        self.series_stiffness.is_some()
    }

    /// Result flags required for an L3 run binding this card (`KILL-SINEW-SEA`, `N15b-19` Round-4
    /// Lead Ruling Note #1): returns `["compliance not modelled"]` whenever the card declares
    /// compliance and the compliant element (`N15b-18`) is not present in the build.
    #[must_use]
    pub fn l3_result_flags(&self, compliance_modelled: bool) -> Vec<&'static str> {
        if self.declares_compliance() && !compliance_modelled {
            vec![COMPLIANCE_NOT_MODELLED_FLAG]
        } else {
            Vec::new()
        }
    }

    /// Canonical BLAKE3 content digest of the actuator card.
    pub fn digest(&self) -> Result<Blake3, CanonError> {
        let cb = to_canonical(self)?;
        Ok(hash_blob(cb.as_bytes()))
    }
}

impl Canonical for ActuatorCard {
    fn write(&self, v: CanonValue<'_>) -> Result<(), CanonError> {
        v.object(|o| {
            o.str("schema", &self.schema)?;
            o.str("card_id", &self.card_id)?;
            o.str("provenance", self.provenance.as_str())?;
            o.f64_shortest("torque_constant_nm_per_a", self.torque_constant.value())?;
            o.f64_shortest("phase_resistance_ohm", self.phase_resistance.value())?;
            o.f64_shortest("phase_inductance_h", self.phase_inductance.value())?;
            o.f64_shortest("rotor_inertia_kg_m2", self.rotor_inertia.value())?;
            o.f64_shortest("gear_ratio", self.gear_ratio.value())?;
            o.f64_shortest("efficiency", self.efficiency.value())?;
            o.f64_shortest("max_phase_current_a", self.max_phase_current.value())?;
            o.f64_shortest("max_bus_voltage_v", self.max_bus_voltage.value())?;
            o.f64_shortest("heat_capacity_j_per_k", self.heat_capacity.value())?;
            o.f64_shortest(
                "thermal_resistance_k_per_w",
                self.thermal_resistance.value(),
            )?;
            o.f64_shortest("max_winding_temp_k", self.max_winding_temp.value())?;
            if let Some(k) = self.series_stiffness {
                o.f64_shortest("series_stiffness_nm_per_rad", k.value())?;
            }
            Ok(())
        })
    }
}
