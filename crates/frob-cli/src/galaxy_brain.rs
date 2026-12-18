#![deny(unsafe_code)]

//! Galaxy-Brain Transparency Card renderer (`--explain-level 0..3`, `RCB-14`,
//! `GALAXY-BRAIN.md` §1–§7).
//!
//! Determinism class D0; zero `unsafe`; zero stdout/stderr printing (returns
//! structured strings/JSON so callers own output; rule L-7).
//!
//! Enforces the strict 5-mandatory-field Level-2 contract:
//!   1. `equation`
//!   2. `substituted_values`
//!   3. `intuition`
//!   4. `validity_assumptions`
//!   5. `what_would_change_decision`

/// Progressive disclosure level (`--explain-level 0..3`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum ExplainLevel {
    /// Concise verdict only (default, zero visual overhead).
    Level0Verdict = 0,
    /// Plain-English intuition + key numeric values.
    Level1Intuition = 1,
    /// Full Galaxy-Brain Card with all 5 mandatory fields validated non-empty.
    Level2Card = 2,
    /// Full raw proof witness / dual vector / e-process wealth trajectory.
    Level3Witness = 3,
}

impl ExplainLevel {
    /// Parse `--explain-level <0|1|2|3>` fail-closed.
    pub fn from_u8(raw: u8) -> Result<Self, GalaxyBrainError> {
        match raw {
            0 => Ok(Self::Level0Verdict),
            1 => Ok(Self::Level1Intuition),
            2 => Ok(Self::Level2Card),
            3 => Ok(Self::Level3Witness),
            _ => Err(GalaxyBrainError::InvalidExplainLevel(raw)),
        }
    }
}

/// Complete Galaxy-Brain Transparency Card payload (`frob.galaxy-brain-card/1`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GalaxyBrainCard {
    pub subsystem: String,
    pub verdict: String,
    pub equation: String,
    pub substituted_values: String,
    pub intuition: String,
    pub validity_assumptions: String,
    pub what_would_change_decision: String,
    pub raw_witness_json: Option<String>,
}

/// Fail-closed validation errors for Galaxy-Brain card rendering.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GalaxyBrainError {
    InvalidExplainLevel(u8),
    MissingMandatoryField(&'static str),
}

impl GalaxyBrainCard {
    /// Validate that all 5 mandatory Level-2 fields are non-empty.
    pub fn validate_level2(&self) -> Result<(), GalaxyBrainError> {
        for (name, val) in [
            ("equation", self.equation.as_str()),
            ("substituted_values", self.substituted_values.as_str()),
            ("intuition", self.intuition.as_str()),
            ("validity_assumptions", self.validity_assumptions.as_str()),
            (
                "what_would_change_decision",
                self.what_would_change_decision.as_str(),
            ),
        ] {
            if val.trim().is_empty() {
                return Err(GalaxyBrainError::MissingMandatoryField(name));
            }
        }
        Ok(())
    }

    /// Render the card at `level`, failing closed if Level >= 2 omits any of the 5 mandatory fields.
    pub fn render(&self, level: ExplainLevel) -> Result<String, GalaxyBrainError> {
        match level {
            ExplainLevel::Level0Verdict => {
                Ok(format!("[{}] verdict={}", self.subsystem, self.verdict))
            }
            ExplainLevel::Level1Intuition => {
                if self.intuition.trim().is_empty() {
                    return Err(GalaxyBrainError::MissingMandatoryField("intuition"));
                }
                Ok(format!(
                    "[{}] verdict={} | intuition={} | values={}",
                    self.subsystem, self.verdict, self.intuition, self.substituted_values
                ))
            }
            ExplainLevel::Level2Card => {
                self.validate_level2()?;
                Ok(format!(
                    "[{}] verdict={}\n  equation: {}\n  substituted_values: {}\n  intuition: {}\n  validity_assumptions: {}\n  what_would_change_decision: {}",
                    self.subsystem,
                    self.verdict,
                    self.equation,
                    self.substituted_values,
                    self.intuition,
                    self.validity_assumptions,
                    self.what_would_change_decision,
                ))
            }
            ExplainLevel::Level3Witness => {
                self.validate_level2()?;
                let witness = self
                    .raw_witness_json
                    .as_deref()
                    .filter(|s| !s.trim().is_empty())
                    .ok_or(GalaxyBrainError::MissingMandatoryField("raw_witness_json"))?;
                Ok(format!(
                    "[{}] verdict={}\n  equation: {}\n  substituted_values: {}\n  intuition: {}\n  validity_assumptions: {}\n  what_would_change_decision: {}\n  raw_witness: {}",
                    self.subsystem,
                    self.verdict,
                    self.equation,
                    self.substituted_values,
                    self.intuition,
                    self.validity_assumptions,
                    self.what_would_change_decision,
                    witness,
                ))
            }
        }
    }
}
