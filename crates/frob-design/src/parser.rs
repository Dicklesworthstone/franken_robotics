//! `.fbot` parser, SI unit conversions, and dimensional-mismatch diagnostics (`RCB-07A`).

use std::collections::BTreeMap;
use std::fmt;

use frob_core::qty::{Length, Mass, Torque};

/// Physical dimension enforced on `.fbot` parameters.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Dimension {
    Length,
    Mass,
    Torque,
    Force,
    Angle,
    Inertia,
    Dimensionless,
}

impl Dimension {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Length => "Length",
            Self::Mass => "Mass",
            Self::Torque => "Torque",
            Self::Force => "Force",
            Self::Angle => "Angle",
            Self::Inertia => "Inertia",
            Self::Dimensionless => "Dimensionless",
        }
    }
}

/// Supported authored SI unit suffix in `.fbot`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SiUnit {
    Meter,
    Millimeter,
    Centimeter,
    Kilogram,
    Gram,
    Newton,
    NewtonMeter,
    Radian,
    Degree,
    KgMeterSq,
    One,
}

impl SiUnit {
    #[must_use]
    pub fn parse(tok: &str) -> Option<Self> {
        match tok {
            "m" => Some(Self::Meter),
            "mm" => Some(Self::Millimeter),
            "cm" => Some(Self::Centimeter),
            "kg" => Some(Self::Kilogram),
            "g" => Some(Self::Gram),
            "N" => Some(Self::Newton),
            "N*m" | "Nm" => Some(Self::NewtonMeter),
            "rad" => Some(Self::Radian),
            "deg" => Some(Self::Degree),
            "kg*m^2" => Some(Self::KgMeterSq),
            "1" | "" => Some(Self::One),
            _ => None,
        }
    }

    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Meter => "m",
            Self::Millimeter => "mm",
            Self::Centimeter => "cm",
            Self::Kilogram => "kg",
            Self::Gram => "g",
            Self::Newton => "N",
            Self::NewtonMeter => "N*m",
            Self::Radian => "rad",
            Self::Degree => "deg",
            Self::KgMeterSq => "kg*m^2",
            Self::One => "1",
        }
    }

    #[must_use]
    pub const fn dimension(self) -> Dimension {
        match self {
            Self::Meter | Self::Millimeter | Self::Centimeter => Dimension::Length,
            Self::Kilogram | Self::Gram => Dimension::Mass,
            Self::NewtonMeter => Dimension::Torque,
            Self::Newton => Dimension::Force,
            Self::Radian | Self::Degree => Dimension::Angle,
            Self::KgMeterSq => Dimension::Inertia,
            Self::One => Dimension::Dimensionless,
        }
    }

    /// Multiplicative factor converting authored unit into canonical base SI unit.
    #[must_use]
    pub const fn to_si_scale(self) -> f64 {
        match self {
            Self::Meter
            | Self::Kilogram
            | Self::Newton
            | Self::NewtonMeter
            | Self::Radian
            | Self::KgMeterSq
            | Self::One => 1.0,
            Self::Millimeter | Self::Gram => 1e-3,
            Self::Centimeter => 1e-2,
            Self::Degree => std::f64::consts::PI / 180.0,
        }
    }
}

/// Authored quantity preserving both raw unit and SI base value.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ParsedUnitQuantity {
    pub raw_value: f64,
    pub unit: SiUnit,
}

impl ParsedUnitQuantity {
    /// Convert into canonical SI base numeric value.
    #[must_use]
    pub fn to_si_value(self) -> f64 {
        self.raw_value * self.unit.to_si_scale()
    }

    #[must_use]
    pub const fn dimension(self) -> Dimension {
        self.unit.dimension()
    }
}

/// Structured `.fbot` syntax or dimensional diagnostic (`RCB-07A`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DesignDiagnostic {
    pub line: usize,
    pub field: String,
    pub expected_dimension: Option<Dimension>,
    pub observed_dimension: Option<Dimension>,
    pub message: String,
}

impl fmt::Display for DesignDiagnostic {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "line {} field `{}`: {}",
            self.line, self.field, self.message
        )
    }
}

impl std::error::Error for DesignDiagnostic {}

/// Canonical parsed `.fbot` robot design document.
#[derive(Debug, Clone, PartialEq)]
pub struct FbotDocument {
    pub name: String,
    pub family: String,
    pub params: BTreeMap<String, ParsedUnitQuantity>,
}

impl FbotDocument {
    /// Fetch a length parameter as a typed `frob_core::qty::Length`.
    #[must_use]
    pub fn length_param(&self, key: &str) -> Option<Length> {
        let q = self.params.get(key)?;
        (q.dimension() == Dimension::Length).then(|| Length::new(q.to_si_value()))
    }

    /// Fetch a mass parameter as a typed `frob_core::qty::Mass`.
    #[must_use]
    pub fn mass_param(&self, key: &str) -> Option<Mass> {
        let q = self.params.get(key)?;
        (q.dimension() == Dimension::Mass).then(|| Mass::new(q.to_si_value()))
    }

    /// Fetch a torque parameter as a typed `frob_core::qty::Torque`.
    #[must_use]
    pub fn torque_param(&self, key: &str) -> Option<Torque> {
        let q = self.params.get(key)?;
        (q.dimension() == Dimension::Torque).then(|| Torque::new(q.to_si_value()))
    }
}

/// Determine expected physical dimension for canonical `.fbot` parameter names.
#[must_use]
pub fn expected_dimension_for_field(field: &str) -> Option<Dimension> {
    if field.contains("radius")
        || field.contains("length")
        || field.contains("width")
        || field.contains("height")
        || field.contains("track")
        || field.contains("wheelbase")
        || field.contains("lip")
    {
        Some(Dimension::Length)
    } else if field.contains("mass") {
        Some(Dimension::Mass)
    } else if field.contains("torque") {
        Some(Dimension::Torque)
    } else if field.contains("force") || field.contains("load") {
        Some(Dimension::Force)
    } else if field.contains("angle") || field.contains("slope") {
        Some(Dimension::Angle)
    } else if field.contains("inertia")
        || field.starts_with("ixx")
        || field.starts_with("iyy")
        || field.starts_with("izz")
    {
        Some(Dimension::Inertia)
    } else if field.contains("friction")
        || field.contains("mu")
        || field.contains("ratio")
        || field.contains("dof")
        || field.contains("legs")
    {
        Some(Dimension::Dimensionless)
    } else {
        None
    }
}

/// Parse an `.fbot` specification and validate all dimensional fields (`D0`).
pub fn parse_fbot(src: &str) -> Result<FbotDocument, DesignDiagnostic> {
    let mut name = String::new();
    let mut family = String::new();
    let mut params = BTreeMap::new();

    for (idx, raw_line) in src.lines().enumerate() {
        let line_no = idx + 1;
        let line = raw_line.split('#').next().unwrap_or("").trim();
        if line.is_empty() {
            continue;
        }
        let Some((lhs, rhs)) = line.split_once('=') else {
            return Err(DesignDiagnostic {
                line: line_no,
                field: "<syntax>".to_owned(),
                expected_dimension: None,
                observed_dimension: None,
                message: "expected `key = value [unit]`".to_owned(),
            });
        };
        let key = lhs.trim();
        let val = rhs.trim();
        if key == "name" {
            name = val.trim_matches('"').to_owned();
            continue;
        }
        if key == "family" {
            family = val.trim_matches('"').to_owned();
            continue;
        }

        let mut parts = val.split_whitespace();
        let num_tok = parts.next().ok_or_else(|| DesignDiagnostic {
            line: line_no,
            field: key.to_owned(),
            expected_dimension: expected_dimension_for_field(key),
            observed_dimension: None,
            message: "missing numeric value".to_owned(),
        })?;
        let raw_value: f64 = num_tok.parse().map_err(|_| DesignDiagnostic {
            line: line_no,
            field: key.to_owned(),
            expected_dimension: expected_dimension_for_field(key),
            observed_dimension: None,
            message: format!("invalid numeric literal `{num_tok}`"),
        })?;
        if !raw_value.is_finite() {
            return Err(DesignDiagnostic {
                line: line_no,
                field: key.to_owned(),
                expected_dimension: expected_dimension_for_field(key),
                observed_dimension: None,
                message: "non-finite literal forbidden".to_owned(),
            });
        }
        let unit_tok = parts.next().unwrap_or("1");
        if let Some(extra) = parts.next() {
            return Err(DesignDiagnostic {
                line: line_no,
                field: key.to_owned(),
                expected_dimension: expected_dimension_for_field(key),
                observed_dimension: None,
                message: format!("unexpected trailing token `{extra}`"),
            });
        }
        let unit = SiUnit::parse(unit_tok).ok_or_else(|| DesignDiagnostic {
            line: line_no,
            field: key.to_owned(),
            expected_dimension: expected_dimension_for_field(key),
            observed_dimension: None,
            message: format!("unknown SI unit `{unit_tok}`"),
        })?;

        if let Some(expected) = expected_dimension_for_field(key) {
            let observed = unit.dimension();
            if observed != expected {
                return Err(DesignDiagnostic {
                    line: line_no,
                    field: key.to_owned(),
                    expected_dimension: Some(expected),
                    observed_dimension: Some(observed),
                    message: format!(
                        "dimensional mismatch: expected {}, observed {} (unit `{}`)",
                        expected.as_str(),
                        observed.as_str(),
                        unit.as_str()
                    ),
                });
            }
        }
        params.insert(key.to_owned(), ParsedUnitQuantity { raw_value, unit });
    }

    if name.is_empty() {
        return Err(DesignDiagnostic {
            line: 1,
            field: "name".to_owned(),
            expected_dimension: None,
            observed_dimension: None,
            message: "missing required `name = \"...\"`".to_owned(),
        });
    }
    if family.is_empty() {
        family = "custom".to_owned();
    }
    Ok(FbotDocument {
        name,
        family,
        params,
    })
}

/// Deterministically render a canonical `.fbot` source string (`D0`).
#[must_use]
pub fn render_canonical_fbot(doc: &FbotDocument) -> String {
    let mut out = String::new();
    out.push_str(&format!("name = \"{}\"\n", doc.name));
    out.push_str(&format!("family = \"{}\"\n", doc.family));
    for (k, q) in &doc.params {
        if q.unit == SiUnit::One {
            out.push_str(&format!("{k} = {}\n", q.raw_value));
        } else {
            out.push_str(&format!("{k} = {} {}\n", q.raw_value, q.unit.as_str()));
        }
    }
    out
}
