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

use frob_verbs::{dispatch::WireEnvelope, envelope::Tree};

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

    /// Parse a CLI string argument for `--explain-level` fail-closed.
    pub fn parse_str(raw: &str) -> Result<Self, GalaxyBrainError> {
        let trimmed = raw.trim();
        let n = trimmed
            .parse::<u8>()
            .map_err(|_| GalaxyBrainError::InvalidExplainLevel(u8::MAX))?;
        Self::from_u8(n)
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

    /// Construct a validated [`GalaxyBrainCard`] generically from any `frob.envelope/1` wire response.
    ///
    /// Keeps `frob-cli` free of per-verb branches (`ADR-TETHER-02`) while populating all five
    /// mandatory Level-2 fields and the full canonical JSON witness for Level 3 directly from
    /// the envelope's verdict, evidence block, result/job/refusal payload, and repairs.
    #[must_use]
    pub fn from_wire_envelope(answer: &WireEnvelope) -> Self {
        let tree = answer.tree();
        let exit = answer.exit().code();
        let subsystem = tree
            .get("verb")
            .and_then(Tree::as_str)
            .filter(|s| !s.trim().is_empty())
            .unwrap_or("frob")
            .to_owned();

        let ev = tree.get("evidence");
        let ev_str = |k: &str, fallback: &str| -> String {
            ev.and_then(|e| e.get(k))
                .and_then(Tree::as_str)
                .filter(|s| !s.trim().is_empty())
                .unwrap_or(fallback)
                .to_owned()
        };
        let ev_class = ev_str("class", "Unverified");
        let ev_tier = ev_str("tier", "static");
        let ev_det = ev_str("determinism", "D0");
        let ev_reality = ev_str("reality", "no-claim");
        let ev_receipt = ev_str("stack_receipt", "none");
        let ev_model = ev_str("model_id", "none");
        let stack_dev = ev
            .and_then(|e| e.get("stack_dev"))
            .and_then(Tree::as_bool)
            .unwrap_or(false);

        let validity_assumptions = format!(
            "class={ev_class}, tier={ev_tier}, determinism={ev_det}, reality={ev_reality}, stack_receipt={ev_receipt}, stack_dev={stack_dev}"
        );

        let next_action_cmds: Vec<String> = tree
            .get("next_actions")
            .and_then(Tree::as_array)
            .map(|arr| {
                arr.iter()
                    .filter_map(|item| item.get("command").and_then(Tree::as_str))
                    .map(str::to_owned)
                    .collect()
            })
            .unwrap_or_default();

        if let Some(refusal) = tree.get("refusal") {
            let code = answer.refusal_code().unwrap_or("unknown");
            let message = refusal
                .get("message")
                .and_then(Tree::as_str)
                .filter(|s| !s.trim().is_empty())
                .unwrap_or("operation refused by verb contract");
            let pointer = refusal
                .get("pointer")
                .and_then(Tree::as_str)
                .filter(|s| !s.trim().is_empty())
                .unwrap_or("/");
            let observed = refusal
                .get("observed")
                .and_then(Tree::as_str)
                .unwrap_or("-");
            let required = refusal
                .get("required")
                .and_then(Tree::as_str)
                .unwrap_or("-");
            let repairs: Vec<String> = refusal
                .get("repairs")
                .and_then(Tree::as_array)
                .map(|arr| {
                    arr.iter()
                        .filter_map(|item| {
                            item.get("action")
                                .or_else(|| item.get("command"))
                                .or_else(|| item.get("description"))
                                .and_then(Tree::as_str)
                                .or_else(|| item.as_str())
                        })
                        .map(str::to_owned)
                        .collect()
                })
                .unwrap_or_default();
            let what_changes = if !repairs.is_empty() {
                format!("Apply repair(s): {}", repairs.join("; "))
            } else if !next_action_cmds.is_empty() {
                format!("Next actions: {}", next_action_cmds.join("; "))
            } else {
                format!(
                    "Satisfy required constraint `{required}` at `{pointer}` and re-run `{subsystem}`."
                )
            };

            return Self {
                subsystem,
                verdict: format!("REFUSED({code})"),
                equation: format!("exit == {exit} ∧ refusal.code == {code} @ {pointer}"),
                substituted_values: format!("observed={observed}; required={required}"),
                intuition: message.to_owned(),
                validity_assumptions,
                what_would_change_decision: what_changes,
                raw_witness_json: Some(answer.as_str().to_owned()),
            };
        }

        let verdict = match exit {
            0 => "PASS".to_owned(),
            2 => "FINDINGS".to_owned(),
            8 => "PENDING".to_owned(),
            n => format!("EXIT({n})"),
        };

        let payload_preview = tree
            .get("result")
            .or_else(|| tree.get("job"))
            .and_then(|v| v.to_canonical().ok())
            .map(|c| truncate_preview(c.as_str(), 220))
            .unwrap_or_else(|| "{}".to_owned());

        let what_changes = if !next_action_cmds.is_empty() {
            format!("Next actions: {}", next_action_cmds.join("; "))
        } else if exit == 2 {
            format!(
                "Resolve reported findings in `{subsystem}` (use --explain-level 3 or --json for full payload) to reach exit 0."
            )
        } else {
            format!(
                "Any change to inputs, stack_receipt ({ev_receipt}), or model_id ({ev_model}) triggers re-evaluation of this {ev_class}/{ev_reality} verdict."
            )
        };

        let intuition = match exit {
            0 => format!(
                "Verb `{subsystem}` completed cleanly (exit 0) under {ev_class} evidence on tier={ev_tier} ({ev_reality})."
            ),
            2 => format!(
                "Verb `{subsystem}` completed with findings (exit 2) under {ev_class} evidence on tier={ev_tier} ({ev_reality})."
            ),
            8 => format!(
                "Verb `{subsystem}` accepted work as asynchronous job (exit 8) under tier={ev_tier}."
            ),
            n => format!(
                "Verb `{subsystem}` exited with code {n} under {ev_class} evidence on tier={ev_tier}."
            ),
        };

        Self {
            subsystem,
            verdict: verdict.clone(),
            equation: format!(
                "exit == {exit} ({verdict}) | evidence.class={ev_class}, tier={ev_tier}, det={ev_det}"
            ),
            substituted_values: format!("model_id={ev_model}; payload={payload_preview}"),
            intuition,
            validity_assumptions,
            what_would_change_decision: what_changes,
            raw_witness_json: Some(answer.as_str().to_owned()),
        }
    }
}

fn truncate_preview(s: &str, max_chars: usize) -> String {
    let mut chars = s.chars();
    let head: String = chars.by_ref().take(max_chars).collect();
    if chars.next().is_some() {
        format!("{head}...")
    } else {
        head
    }
}
