#![forbid(unsafe_code)]

//! Exact mission document (`.fmission`, schema `frob.mission/1`) for `docking` and `stance`
//! templates (`RC2-24`, `BD-129`, `BD-130`).
//!
//! Stores design parameter ranges as exact rationals (`Ratio`), world sets, observation
//! contracts, and explicit quantifier order — echoed in plain English so quantifier reversals
//! are always visible. Refuses out-of-range inputs with structured observed/required errors
//! and never clamps. Determinism D0; zero `unsafe`; zero stdout/stderr.

use std::fmt;

use frob_core::auth::NoAuthorization;
use frob_core::canon::{CanonError, CanonInt, CanonWriter, CanonicalBytes, Value};
use frob_core::id::{Blake3, hash_blob};
use frob_core::json::{Json, Limits, admit};
use frob_core::proof::Ratio;

use crate::rat::{RatError, RatInterval, format_ratio, parse_ratio};

/// Canonical schema identifier for `.fmission` documents.
pub const MISSION_DOC_SCHEMA: &str = "frob.mission/1";

/// Supported exact mission templates.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MissionTemplate {
    Docking,
    Stance,
}

impl MissionTemplate {
    pub fn parse(raw: &str) -> Result<Self, MissionDocError> {
        match raw.trim() {
            "docking" => Ok(Self::Docking),
            "stance" => Ok(Self::Stance),
            other => Err(MissionDocError::out_of_range(
                "/template",
                other,
                "docking | stance",
                "frob mission new --template docking --json",
            )),
        }
    }

    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Docking => "docking",
            Self::Stance => "stance",
        }
    }
}

/// Explicit quantifier ordering for mission synthesis.
///
/// Reversing the quantifier order changes the mathematical question from
/// *"one policy/stance works for every world/payload"* to
/// *"for each world/payload separately, some policy/stance works"*.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum QuantifierOrder {
    /// Normal order: `exists design/causal-policy, forall admitted worlds/payloads`.
    JointForAllWorlds,
    /// Reversed order: `forall admitted worlds/payloads, exists policy/design`.
    PerWorldExists,
}

impl QuantifierOrder {
    pub fn parse(raw: &str) -> Result<Self, MissionDocError> {
        match raw.trim() {
            "joint"
            | "normal"
            | "exists-policy-forall-worlds"
            | "exists-stance-forall-loads"
            | "exists_forall" => Ok(Self::JointForAllWorlds),
            "reversed"
            | "per-world"
            | "forall-worlds-exists-policy"
            | "forall-loads-exists-stance"
            | "forall_exists" => Ok(Self::PerWorldExists),
            other => Err(MissionDocError::out_of_range(
                "/quantifiers",
                other,
                "exists-policy-forall-worlds | forall-worlds-exists-policy | exists-stance-forall-loads | forall-loads-exists-stance",
                "Pass --set quantifiers=exists-policy-forall-worlds or --set quantifiers=forall-worlds-exists-policy",
            )),
        }
    }

    #[must_use]
    pub const fn code(self, template: MissionTemplate) -> &'static str {
        match (template, self) {
            (MissionTemplate::Docking, Self::JointForAllWorlds) => "exists-policy-forall-worlds",
            (MissionTemplate::Docking, Self::PerWorldExists) => "forall-worlds-exists-policy",
            (MissionTemplate::Stance, Self::JointForAllWorlds) => "exists-stance-forall-loads",
            (MissionTemplate::Stance, Self::PerWorldExists) => "forall-loads-exists-stance",
        }
    }

    /// Plain-English echo of the exact quantifier statement so reversals cannot be missed.
    #[must_use]
    pub const fn plain_english(self, template: MissionTemplate) -> &'static str {
        match (template, self) {
            (MissionTemplate::Docking, Self::JointForAllWorlds) => {
                "One causal controller for every admitted world: there exists a single causal policy that docks the cart to (x=1, v=0) for all admitted actuator gains and all allowed velocity-reading errors."
            }
            (MissionTemplate::Docking, Self::PerWorldExists) => {
                "REVERSED quantifiers (per-world policy): for each admitted actuator gain separately, there exists some controller that docks that world alone (not a single controller that handles every world)."
            }
            (MissionTemplate::Stance, Self::JointForAllWorlds) => {
                "One stance for every allowed payload: for each stance geometry, there exists an adjustable force allocation keeping all foot forces in [floor, capacity] for all payloads in the load box."
            }
            (MissionTemplate::Stance, Self::PerWorldExists) => {
                "REVERSED quantifiers (per-payload stance): for every allowed payload in the load box separately, there exists some stance in the design family that carries that single payload (not one stance carrying every payload)."
            }
        }
    }

    #[must_use]
    pub const fn formal_prefix(self, template: MissionTemplate) -> &'static [&'static str] {
        match (template, self) {
            (MissionTemplate::Docking, Self::JointForAllWorlds) => &[
                "exists_causal_policy_per_design",
                "forall_admitted_worlds",
                "forall_admitted_executions",
            ],
            (MissionTemplate::Docking, Self::PerWorldExists) => &[
                "forall_admitted_worlds",
                "exists_policy_per_world",
                "forall_admitted_executions",
            ],
            (MissionTemplate::Stance, Self::JointForAllWorlds) => &[
                "exists_causal_policy_per_design",
                "forall_admitted_worlds",
                "forall_admitted_executions",
            ],
            (MissionTemplate::Stance, Self::PerWorldExists) => &[
                "forall_admitted_loads",
                "exists_stance_in_family",
                "exists_force_allocation",
            ],
        }
    }
}

/// Structured input-validation error (`FROB-REF-802` / out-of-range refusal, never clamped).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MissionDocError {
    pub pointer: String,
    pub observed: String,
    pub required: String,
    pub message: String,
    pub repair: String,
}

impl MissionDocError {
    pub fn out_of_range(
        pointer: impl Into<String>,
        observed: impl Into<String>,
        required: impl Into<String>,
        repair: impl Into<String>,
    ) -> Self {
        let pointer = pointer.into();
        let observed = observed.into();
        let required = required.into();
        let message = format!(
            "mission input at {pointer} is out of range or invalid: observed `{observed}`, required `{required}`"
        );
        Self {
            pointer,
            observed,
            required,
            message,
            repair: repair.into(),
        }
    }

    pub fn from_rat(pointer: &str, err: RatError, repair: &str) -> Self {
        Self::out_of_range(
            pointer,
            err.to_string(),
            "exact rational (integer, p/q, or finite decimal)",
            repair,
        )
    }
}

impl fmt::Display for MissionDocError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for MissionDocError {}

/// Exact closed range `[lo, hi]` for a design or world parameter (`lo <= hi`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ParamRange {
    pub lo: Ratio,
    pub hi: Ratio,
}

impl ParamRange {
    pub fn new(lo: Ratio, hi: Ratio, pointer: &str) -> Result<Self, MissionDocError> {
        if lo > hi {
            return Err(MissionDocError::out_of_range(
                pointer,
                format!("{lo}..{hi}"),
                "lo <= hi",
                format!("Pass --set with ordered endpoints `{hi}..{lo}`"),
            ));
        }
        Ok(Self { lo, hi })
    }

    #[must_use]
    pub const fn point(x: Ratio) -> Self {
        Self { lo: x, hi: x }
    }

    #[must_use]
    pub fn is_point(self) -> bool {
        self.lo == self.hi
    }

    #[must_use]
    pub fn as_closed_interval(self) -> RatInterval {
        RatInterval {
            lo: self.lo,
            hi: self.hi,
            lo_closed: true,
            hi_closed: true,
        }
    }

    pub fn parse(raw: &str, pointer: &str) -> Result<Self, MissionDocError> {
        let trimmed = raw.trim();
        if let Some((a, b)) = trimmed.split_once("..") {
            let lo = parse_ratio(a)
                .map_err(|e| MissionDocError::from_rat(pointer, e, "Use exact lo..hi bounds"))?;
            let hi = parse_ratio(b)
                .map_err(|e| MissionDocError::from_rat(pointer, e, "Use exact lo..hi bounds"))?;
            Self::new(lo, hi, pointer)
        } else {
            let v = parse_ratio(trimmed)
                .map_err(|e| MissionDocError::from_rat(pointer, e, "Use exact rational p/q"))?;
            Ok(Self::point(v))
        }
    }
}

/// Complete specification for the three-tick docking observation game (`NS-22`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DockingSpec {
    pub model: String,
    /// Positive unique actuator gains (`{1, 2}` by default).
    pub gains: Vec<Ratio>,
    /// Actuator command bound range `U in [1/2, 1]` (default fixed `3/4`).
    pub command_bound: ParamRange,
    /// Velocity reading error radius range `eps >= 0` (default fixed `0`, or range like `0..1/2`).
    pub reading_error: ParamRange,
    /// Time at which the time-1 velocity packet arrives (`>= 1`; `<= 1` is on-time before decision 1).
    pub packet_arrival_time: Ratio,
    /// Negative-control switch: when true, observations from all worlds are merged into one
    /// indistinguishable channel (so no world-distinguishing reading exists).
    pub merge_observations: bool,
}

impl DockingSpec {
    /// Default `NS-22` / `KA-023` fixture: gains `{1, 2}`, `U = 3/4`, `eps = 0`, `packet_arrival = 1`.
    #[must_use]
    pub fn default_fixture() -> Self {
        Self {
            model: "docking:three-tick-rail-1d".to_owned(),
            gains: vec![Ratio::from_int(1), Ratio::from_int(2)],
            command_bound: ParamRange::point(Ratio::new(3, 4).expect("constant")),
            reading_error: ParamRange::point(Ratio::zero()),
            packet_arrival_time: Ratio::one(),
            merge_observations: false,
        }
    }

    pub fn validate(&self) -> Result<(), MissionDocError> {
        if self.model.trim().is_empty() || self.model.len() > 4096 {
            return Err(MissionDocError::out_of_range(
                "/docking/model",
                &self.model,
                "1..=4096 non-blank UTF-8 bytes",
                "Set a non-empty model identifier with --set model=docking:three-tick-rail-1d",
            ));
        }
        if self.gains.is_empty() || self.gains.len() > 64 {
            return Err(MissionDocError::out_of_range(
                "/docking/gains",
                format!("len={}", self.gains.len()),
                "1..=64 unique positive rational gains",
                "Pass --set gains=1,2",
            ));
        }
        for (i, &g) in self.gains.iter().enumerate() {
            if g <= Ratio::zero() {
                return Err(MissionDocError::out_of_range(
                    format!("/docking/gains/{i}"),
                    format_ratio(g),
                    "gain > 0",
                    "Use strictly positive gains such as --set gains=1,2",
                ));
            }
            if self.gains[..i].contains(&g) {
                return Err(MissionDocError::out_of_range(
                    format!("/docking/gains/{i}"),
                    format_ratio(g),
                    "unique positive gains",
                    "Remove duplicate gain entries in --set gains=...",
                ));
            }
        }
        let half = Ratio::new(1, 2).expect("constant");
        if self.command_bound.lo < half || self.command_bound.hi > Ratio::one() {
            return Err(MissionDocError::out_of_range(
                "/docking/command_bound",
                format!("{}..{}", self.command_bound.lo, self.command_bound.hi),
                "1/2 <= command_bound <= 1",
                "Pass --set command_bound=3/4 (within [1/2, 1])",
            ));
        }
        if self.reading_error.lo.is_neg() {
            return Err(MissionDocError::out_of_range(
                "/docking/reading_error",
                format!("{}..{}", self.reading_error.lo, self.reading_error.hi),
                "reading_error >= 0",
                "Pass --set reading_error=1/4 (nonnegative)",
            ));
        }
        if self.packet_arrival_time < Ratio::one() {
            return Err(MissionDocError::out_of_range(
                "/docking/packet_arrival_time",
                format_ratio(self.packet_arrival_time),
                "packet_arrival_time >= 1 (cannot arrive before time-1 sample)",
                "Pass --set packet_arrival=1 (on-time) or --set packet_arrival=3 (late)",
            ));
        }
        if !self.command_bound.is_point() && !self.reading_error.is_point() {
            return Err(MissionDocError::out_of_range(
                "/docking",
                format!(
                    "command_bound={}..{}, reading_error={}..{}",
                    self.command_bound.lo,
                    self.command_bound.hi,
                    self.reading_error.lo,
                    self.reading_error.hi
                ),
                "at most one docking range parameter varying at a time",
                "Fix either command_bound or reading_error to a single rational value",
            ));
        }
        Ok(())
    }
}

/// Complete specification for the rectangular four-foot static stance family (`NS-13`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StanceSpec {
    pub model: String,
    /// Ordered port identifiers (default `["++", "+-", "-+", "--"]`).
    pub ports: [String; 4],
    /// Footprint half-length `a > 0` in metres (default `1/3 m`).
    pub half_length_m: Ratio,
    /// Footprint half-width range `b in [b_min, b_max]`, `b_min > 0` (default `1/6..3/10 m`).
    pub half_width_m: ParamRange,
    /// Optional footprint x-center shift range `dx` in metres (default `0..0`, used for
    /// exact quantifier-reversal scenarios where `forall loads exists stance` differs from
    /// `exists stance forall loads`).
    pub center_shift_x_m: ParamRange,
    /// Total robot weight `W > 0` in newtons (default `400 N`).
    pub weight_newton: Ratio,
    /// Per-foot upper force capacities in newtons (default `[160, 160, 160, 160] N`).
    pub capacities_newton: [Ratio; 4],
    /// Per-foot lower force floors in newtons (default `[0, 0, 0, 0] N`).
    pub force_floors_newton: [Ratio; 4],
    /// Horizontal first-moment load box `P_x in [px_lo, px_hi]` (`N*m`, default `-60..60`).
    pub load_px: [Ratio; 2],
    /// Horizontal first-moment load box `P_y in [py_lo, py_hi]` (`N*m`, default `-30..30`).
    pub load_py: [Ratio; 2],
}

impl StanceSpec {
    /// Default `NS-13` rectangular stance fixture with exact boundary at `b = 3/14 m`.
    #[must_use]
    pub fn default_fixture() -> Self {
        Self {
            model: "stance:rect4-normalized-load-vertex".to_owned(),
            ports: [
                "++".to_owned(),
                "+-".to_owned(),
                "-+".to_owned(),
                "--".to_owned(),
            ],
            half_length_m: Ratio::new(1, 3).expect("constant"),
            half_width_m: ParamRange {
                lo: Ratio::new(1, 6).expect("constant"),
                hi: Ratio::new(3, 10).expect("constant"),
            },
            center_shift_x_m: ParamRange::point(Ratio::zero()),
            weight_newton: Ratio::from_int(400),
            capacities_newton: [Ratio::from_int(160); 4],
            force_floors_newton: [Ratio::zero(); 4],
            load_px: [Ratio::from_int(-60), Ratio::from_int(60)],
            load_py: [Ratio::from_int(-30), Ratio::from_int(30)],
        }
    }

    pub fn validate(&self) -> Result<(), MissionDocError> {
        if self.model.trim().is_empty() || self.model.len() > 4096 {
            return Err(MissionDocError::out_of_range(
                "/stance/model",
                &self.model,
                "1..=4096 non-blank UTF-8 bytes",
                "Pass --set model=stance:rect4-normalized-load-vertex",
            ));
        }
        if self.half_length_m <= Ratio::zero() {
            return Err(MissionDocError::out_of_range(
                "/stance/half_length_m",
                format_ratio(self.half_length_m),
                "half_length_m > 0",
                "Pass --set half_length=1/3",
            ));
        }
        if self.half_width_m.lo <= Ratio::zero() {
            return Err(MissionDocError::out_of_range(
                "/stance/half_width_m",
                format!("{}..{}", self.half_width_m.lo, self.half_width_m.hi),
                "0 < half_width_min <= half_width_max",
                "Pass --set half_width=1/6..3/10",
            ));
        }
        if self.weight_newton <= Ratio::zero() {
            return Err(MissionDocError::out_of_range(
                "/stance/weight_newton",
                format_ratio(self.weight_newton),
                "weight_newton > 0",
                "Pass --set weight=400",
            ));
        }
        for i in 0..4 {
            if self.force_floors_newton[i].is_neg()
                || self.force_floors_newton[i] > self.capacities_newton[i]
            {
                return Err(MissionDocError::out_of_range(
                    format!("/stance/force_bounds/{i}"),
                    format!(
                        "floor={}, capacity={}",
                        self.force_floors_newton[i], self.capacities_newton[i]
                    ),
                    "0 <= force_floor <= capacity",
                    "Pass --set floor=0 --set capacity=160",
                ));
            }
        }
        if self.load_px[0] >= self.load_px[1] {
            return Err(MissionDocError::out_of_range(
                "/stance/load_px",
                format!("{}..{}", self.load_px[0], self.load_px[1]),
                "px_lo < px_hi (strictly positive width)",
                "Pass --set px=-60..60",
            ));
        }
        if self.load_py[0] >= self.load_py[1] {
            return Err(MissionDocError::out_of_range(
                "/stance/load_py",
                format!("{}..{}", self.load_py[0], self.load_py[1]),
                "py_lo < py_hi (strictly positive width)",
                "Pass --set py=-30..30",
            ));
        }
        if !self.half_width_m.is_point() && !self.center_shift_x_m.is_point() {
            return Err(MissionDocError::out_of_range(
                "/stance",
                "both half_width and center_shift_x are ranges",
                "vary either half_width or center_shift_x (at most one design range)",
                "Fix half_width to a single value when varying center_shift_x",
            ));
        }
        Ok(())
    }
}

/// Template-specific mission body.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MissionBody {
    Docking(Box<DockingSpec>),
    Stance(Box<StanceSpec>),
}

/// Complete `.fmission` document (`frob.mission/1`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExactMissionDoc {
    pub schema: String,
    pub family: String,
    pub quantifiers: QuantifierOrder,
    pub budget_steps: Option<usize>,
    pub body: MissionBody,
}

impl ExactMissionDoc {
    /// Construct a default mission document for `template` and apply `--set key=value` overrides.
    pub fn from_template(
        template: MissionTemplate,
        overrides: &[String],
    ) -> Result<Self, MissionDocError> {
        let mut doc = match template {
            MissionTemplate::Docking => Self {
                schema: MISSION_DOC_SCHEMA.to_owned(),
                family: "docking-three-tick".to_owned(),
                quantifiers: QuantifierOrder::JointForAllWorlds,
                budget_steps: None,
                body: MissionBody::Docking(Box::new(DockingSpec::default_fixture())),
            },
            MissionTemplate::Stance => Self {
                schema: MISSION_DOC_SCHEMA.to_owned(),
                family: "rectangular-stance-4foot".to_owned(),
                quantifiers: QuantifierOrder::JointForAllWorlds,
                budget_steps: None,
                body: MissionBody::Stance(Box::new(StanceSpec::default_fixture())),
            },
        };
        for item in overrides {
            doc.apply_override(item)?;
        }
        doc.validate()?;
        Ok(doc)
    }

    #[must_use]
    pub const fn template(&self) -> MissionTemplate {
        match &self.body {
            MissionBody::Docking(_) => MissionTemplate::Docking,
            MissionBody::Stance(_) => MissionTemplate::Stance,
        }
    }

    #[must_use]
    pub fn model(&self) -> &str {
        match &self.body {
            MissionBody::Docking(d) => &d.model,
            MissionBody::Stance(s) => &s.model,
        }
    }

    /// Plain-English echo of the document's quantifier order.
    #[must_use]
    pub const fn quantifier_echo(&self) -> &'static str {
        self.quantifiers.plain_english(self.template())
    }

    /// Summary of what the robot observes before acting.
    #[must_use]
    pub fn observation_summary(&self) -> String {
        match &self.body {
            MissionBody::Docking(d) => {
                if d.merge_observations {
                    "MERGED observations: velocity reading channel collapses all worlds into a single uninformative symbol.".to_owned()
                } else {
                    format!(
                        "One velocity sample at t=1 (reading = v[1] + error with |error| <= {}), arriving at t={}.",
                        if d.reading_error.is_point() {
                            format_ratio(d.reading_error.lo)
                        } else {
                            format!("{}..{}", d.reading_error.lo, d.reading_error.hi)
                        },
                        d.packet_arrival_time
                    )
                }
            }
            MissionBody::Stance(_) => {
                "Static load first moments (P_x, P_y) observed before adjustable force allocation."
                    .to_owned()
            }
        }
    }

    /// Apply a single `key=value` override from `--set`.
    pub fn apply_override(&mut self, raw: &str) -> Result<(), MissionDocError> {
        let Some((key_raw, val_raw)) = raw.split_once('=') else {
            return Err(MissionDocError::out_of_range(
                "/set",
                raw,
                "key=value",
                "Pass --set key=value (for example --set command_bound=3/4)",
            ));
        };
        let key = key_raw.trim();
        let val = val_raw.trim();
        match key {
            "family" => {
                if val.is_empty() {
                    return Err(MissionDocError::out_of_range(
                        "/family",
                        val,
                        "non-empty family name",
                        "Pass --set family=docking-three-tick",
                    ));
                }
                self.family = val.to_owned();
                return Ok(());
            }
            "quantifiers" | "quantifier_order" => {
                self.quantifiers = QuantifierOrder::parse(val)?;
                return Ok(());
            }
            "budget_steps" | "budget" => {
                let n = val.parse::<usize>().map_err(|_| {
                    MissionDocError::out_of_range(
                        "/budget_steps",
                        val,
                        "nonnegative integer step budget",
                        "Pass --set budget_steps=100",
                    )
                })?;
                self.budget_steps = Some(n);
                return Ok(());
            }
            _ => {}
        }

        match &mut self.body {
            MissionBody::Docking(d) => match key {
                "model" => d.model = val.to_owned(),
                "gains" | "worlds" => {
                    let mut gains = Vec::new();
                    for part in val.split([',', ';']) {
                        let p = part.trim();
                        if p.is_empty() {
                            return Err(MissionDocError::out_of_range(
                                "/docking/gains",
                                val,
                                "comma-separated positive rationals",
                                "Pass --set gains=1,2 or --set gains=1,33/32,2",
                            ));
                        }
                        gains.push(parse_ratio(p).map_err(|e| {
                            MissionDocError::from_rat("/docking/gains", e, "Pass --set gains=1,2")
                        })?);
                    }
                    d.gains = gains;
                }
                "command_bound" | "u" | "U" => {
                    d.command_bound = ParamRange::parse(val, "/docking/command_bound")?;
                }
                "reading_error" | "eps" | "error" => {
                    d.reading_error = ParamRange::parse(val, "/docking/reading_error")?;
                }
                "packet_arrival" | "packet_arrival_time" | "arrival" => {
                    d.packet_arrival_time = parse_ratio(val).map_err(|e| {
                        MissionDocError::from_rat(
                            "/docking/packet_arrival_time",
                            e,
                            "Pass --set packet_arrival=1 or --set packet_arrival=3",
                        )
                    })?;
                }
                "merge_observations" => {
                    d.merge_observations = parse_bool_strict(val, "/docking/merge_observations")?;
                }
                other => {
                    return Err(MissionDocError::out_of_range(
                        format!("/set/{other}"),
                        other,
                        "gains | command_bound | reading_error | packet_arrival | merge_observations | quantifiers | budget_steps | model | family",
                        "Use a supported docking parameter key with --set",
                    ));
                }
            },
            MissionBody::Stance(s) => match key {
                "model" => s.model = val.to_owned(),
                "half_length" | "half_length_m" | "a" => {
                    s.half_length_m = parse_ratio(val).map_err(|e| {
                        MissionDocError::from_rat(
                            "/stance/half_length_m",
                            e,
                            "Pass --set half_length=1/3",
                        )
                    })?;
                }
                "half_width" | "half_width_m" | "b" => {
                    s.half_width_m = ParamRange::parse(val, "/stance/half_width_m")?;
                }
                "center_shift_x" | "center_shift_x_m" | "dx" => {
                    s.center_shift_x_m = ParamRange::parse(val, "/stance/center_shift_x_m")?;
                }
                "weight" | "weight_newton" | "W" => {
                    s.weight_newton = parse_ratio(val).map_err(|e| {
                        MissionDocError::from_rat(
                            "/stance/weight_newton",
                            e,
                            "Pass --set weight=400",
                        )
                    })?;
                }
                "capacity" | "capacities" | "capacities_newton" => {
                    s.capacities_newton = parse_four_or_scalar(val, "/stance/capacities_newton")?;
                }
                "floor" | "floors" | "force_floors" | "force_floors_newton" => {
                    s.force_floors_newton =
                        parse_four_or_scalar(val, "/stance/force_floors_newton")?;
                }
                "px" | "P_x" | "load_px" => {
                    let r = ParamRange::parse(val, "/stance/load_px")?;
                    s.load_px = [r.lo, r.hi];
                }
                "py" | "P_y" | "load_py" => {
                    let r = ParamRange::parse(val, "/stance/load_py")?;
                    s.load_py = [r.lo, r.hi];
                }
                other => {
                    return Err(MissionDocError::out_of_range(
                        format!("/set/{other}"),
                        other,
                        "half_length | half_width | center_shift_x | weight | capacity | floor | px | py | quantifiers | budget_steps | model | family",
                        "Use a supported stance parameter key with --set",
                    ));
                }
            },
        }
        Ok(())
    }

    pub fn validate(&self) -> Result<(), MissionDocError> {
        if self.schema != MISSION_DOC_SCHEMA {
            return Err(MissionDocError::out_of_range(
                "/schema",
                &self.schema,
                MISSION_DOC_SCHEMA,
                "Generate the mission document with `frob mission new --template docking|stance`",
            ));
        }
        if self.family.trim().is_empty() {
            return Err(MissionDocError::out_of_range(
                "/family",
                &self.family,
                "non-empty family identifier",
                "Pass --set family=docking-three-tick",
            ));
        }
        match &self.body {
            MissionBody::Docking(d) => d.validate(),
            MissionBody::Stance(s) => s.validate(),
        }
    }

    /// Serialize this `.fmission` document to canonical JSON bytes (`frob.mission/1`)
    /// with constant-false `NoAuthorization::VALUE` flags.
    pub fn to_canonical_bytes(&self) -> Result<CanonicalBytes, CanonError> {
        let mut writer = CanonWriter::new();
        self.write_canonical(writer.value()?)?;
        writer.finish()
    }

    /// Content-addressed BLAKE3 digest of this `.fmission` document.
    pub fn digest(&self) -> Result<Blake3, CanonError> {
        Ok(hash_blob(self.to_canonical_bytes()?.as_bytes()))
    }

    fn write_canonical(&self, out: Value<'_>) -> Result<(), CanonError> {
        let tpl = self.template();
        let flags = NoAuthorization::VALUE;
        out.object(|o| {
            o.object("authorization", |a| {
                a.bool("execution_authorized", flags.execution_authorized.as_bool())?;
                a.bool(
                    "hardware_safety_signoff",
                    flags.hardware_safety_signoff.as_bool(),
                )?;
                a.bool(
                    "sim_to_real_certified",
                    flags.sim_to_real_certified.as_bool(),
                )
            })?;
            if let Some(steps) = self.budget_steps {
                let s = i64::try_from(steps).unwrap_or(i64::MAX);
                o.int53("budget_steps", s)?;
            } else {
                o.null("budget_steps")?;
            }
            match &self.body {
                MissionBody::Docking(d) => {
                    o.object("docking", |do_| {
                        do_.member("command_bound", |v| write_range(d.command_bound, v))?;
                        do_.array("gains", |arr| {
                            for &g in &d.gains {
                                arr.push(|v| write_ratio(g, v))?;
                            }
                            Ok(())
                        })?;
                        do_.bool("merge_observations", d.merge_observations)?;
                        do_.str("model", &d.model)?;
                        do_.member("packet_arrival_time", |v| {
                            write_ratio(d.packet_arrival_time, v)
                        })?;
                        do_.member("reading_error", |v| write_range(d.reading_error, v))
                    })?;
                }
                MissionBody::Stance(s) => {
                    o.object("stance", |so| {
                        so.array("capacities_newton", |arr| {
                            for &c in &s.capacities_newton {
                                arr.push(|v| write_ratio(c, v))?;
                            }
                            Ok(())
                        })?;
                        so.member("center_shift_x_m", |v| write_range(s.center_shift_x_m, v))?;
                        so.array("force_floors_newton", |arr| {
                            for &fl in &s.force_floors_newton {
                                arr.push(|v| write_ratio(fl, v))?;
                            }
                            Ok(())
                        })?;
                        so.member("half_length_m", |v| write_ratio(s.half_length_m, v))?;
                        so.member("half_width_m", |v| write_range(s.half_width_m, v))?;
                        so.array("load_px", |arr| {
                            arr.push(|v| write_ratio(s.load_px[0], v))?;
                            arr.push(|v| write_ratio(s.load_px[1], v))
                        })?;
                        so.array("load_py", |arr| {
                            arr.push(|v| write_ratio(s.load_py[0], v))?;
                            arr.push(|v| write_ratio(s.load_py[1], v))
                        })?;
                        so.str("model", &s.model)?;
                        so.array("ports_ordered", |arr| {
                            for p in &s.ports {
                                arr.push_str(p);
                            }
                            Ok(())
                        })?;
                        so.member("weight_newton", |v| write_ratio(s.weight_newton, v))
                    })?;
                }
            }
            o.str("family", &self.family)?;
            o.str("observation_summary", &self.observation_summary())?;
            o.str("quantifier_echo", self.quantifier_echo())?;
            o.str("quantifiers", self.quantifiers.code(tpl))?;
            o.str("schema", &self.schema)?;
            o.str("template", tpl.as_str())
        })
    }

    /// Parse and validate a `.fmission` document from UTF-8 JSON bytes.
    pub fn parse_json_bytes(bytes: &[u8]) -> Result<Self, MissionDocError> {
        let admitted = admit(bytes, &Limits::default()).map_err(|e| {
            MissionDocError::out_of_range(
                "/",
                e.to_string(),
                "valid UTF-8 JSON frob.mission/1 document",
                "Generate a valid .fmission file with `frob mission new --template docking|stance`",
            )
        })?;
        let root = admitted.value();
        if root.as_object().is_none() {
            return Err(MissionDocError::out_of_range(
                "/",
                "non-object JSON",
                "frob.mission/1 JSON object",
                "Pass a JSON mission document created by `frob mission new`",
            ));
        }

        // Reject any true authorization flag immediately.
        if let Some(auth) = root.get("authorization") {
            for flag in [
                "execution_authorized",
                "hardware_safety_signoff",
                "sim_to_real_certified",
            ] {
                if auth.get(flag).and_then(|v| v.as_bool()) != Some(false) {
                    return Err(MissionDocError::out_of_range(
                        format!("/authorization/{flag}"),
                        "missing or not false",
                        "false",
                        "Re-generate the mission document with `frob mission new`; authorization flags must all be false",
                    ));
                }
            }
        }

        let schema = req_str(root, "schema", "/schema")?;
        let template = MissionTemplate::parse(req_str(root, "template", "/template")?)?;
        let family = req_str(root, "family", "/family")?.to_owned();
        let quantifiers = QuantifierOrder::parse(req_str(root, "quantifiers", "/quantifiers")?)?;
        let budget_steps = match root.get("budget_steps") {
            None => None,
            Some(v) if v.is_null() => None,
            Some(v) => {
                let raw = v.as_num_lexeme().ok_or_else(|| {
                    MissionDocError::out_of_range(
                        "/budget_steps",
                        "non-integer",
                        "nonnegative integer or null",
                        "Set budget_steps to a nonnegative integer or null",
                    )
                })?;
                let parsed = raw.parse::<usize>().map_err(|_| {
                    MissionDocError::out_of_range(
                        "/budget_steps",
                        raw,
                        "nonnegative integer",
                        "Set budget_steps to a nonnegative integer",
                    )
                })?;
                Some(parsed)
            }
        };

        let body = match template {
            MissionTemplate::Docking => {
                let d = root.get("docking").ok_or_else(|| {
                    MissionDocError::out_of_range(
                        "/docking",
                        "<missing>",
                        "docking specification object",
                        "Create a docking mission with `frob mission new --template docking`",
                    )
                })?;
                let model = req_str(d, "model", "/docking/model")?.to_owned();
                let gains_arr = d.get("gains").and_then(|v| v.as_array()).ok_or_else(|| {
                    MissionDocError::out_of_range(
                        "/docking/gains",
                        "<missing or non-array>",
                        "array of exact rational strings",
                        "Provide gains such as [\"1\", \"2\"]",
                    )
                })?;
                let mut gains = Vec::with_capacity(gains_arr.len());
                for (i, item) in gains_arr.iter().enumerate() {
                    gains.push(json_ratio(item, &format!("/docking/gains/{i}"))?);
                }
                let command_bound = json_range(
                    d.get("command_bound").ok_or_else(|| {
                        MissionDocError::out_of_range(
                            "/docking/command_bound",
                            "<missing>",
                            "exact rational or [lo, hi] range",
                            "Provide command_bound in [1/2, 1]",
                        )
                    })?,
                    "/docking/command_bound",
                )?;
                let reading_error = json_range(
                    d.get("reading_error").ok_or_else(|| {
                        MissionDocError::out_of_range(
                            "/docking/reading_error",
                            "<missing>",
                            "exact rational or [lo, hi] range",
                            "Provide nonnegative reading_error",
                        )
                    })?,
                    "/docking/reading_error",
                )?;
                let packet_arrival_time = json_ratio(
                    d.get("packet_arrival_time").ok_or_else(|| {
                        MissionDocError::out_of_range(
                            "/docking/packet_arrival_time",
                            "<missing>",
                            "exact rational >= 1",
                            "Provide packet_arrival_time >= 1",
                        )
                    })?,
                    "/docking/packet_arrival_time",
                )?;
                let merge_observations = d
                    .get("merge_observations")
                    .and_then(|v| v.as_bool())
                    .unwrap_or(false);
                MissionBody::Docking(Box::new(DockingSpec {
                    model,
                    gains,
                    command_bound,
                    reading_error,
                    packet_arrival_time,
                    merge_observations,
                }))
            }
            MissionTemplate::Stance => {
                let s = root.get("stance").ok_or_else(|| {
                    MissionDocError::out_of_range(
                        "/stance",
                        "<missing>",
                        "stance specification object",
                        "Create a stance mission with `frob mission new --template stance`",
                    )
                })?;
                let model = req_str(s, "model", "/stance/model")?.to_owned();
                let ports_arr = s
                    .get("ports_ordered")
                    .and_then(|v| v.as_array())
                    .ok_or_else(|| {
                        MissionDocError::out_of_range(
                            "/stance/ports_ordered",
                            "<missing>",
                            "4 ordered port strings",
                            "Provide ports_ordered: [\"++\", \"+-\", \"-+\", \"--\"]",
                        )
                    })?;
                if ports_arr.len() != 4 {
                    return Err(MissionDocError::out_of_range(
                        "/stance/ports_ordered",
                        format!("len={}", ports_arr.len()),
                        "4 ordered port strings",
                        "Provide exactly 4 foot ports",
                    ));
                }
                let mut ports_vec = Vec::with_capacity(4);
                for (i, item) in ports_arr.iter().enumerate() {
                    let p = item.as_str().ok_or_else(|| {
                        MissionDocError::out_of_range(
                            format!("/stance/ports_ordered/{i}"),
                            "<non-string>",
                            "port identifier string",
                            "Provide string port identifiers",
                        )
                    })?;
                    ports_vec.push(p.to_owned());
                }
                let ports: [String; 4] = ports_vec.try_into().expect("checked length 4");
                let half_length_m = json_ratio(
                    s.get("half_length_m").ok_or_else(|| {
                        MissionDocError::out_of_range(
                            "/stance/half_length_m",
                            "<missing>",
                            "positive exact rational",
                            "Provide half_length_m > 0",
                        )
                    })?,
                    "/stance/half_length_m",
                )?;
                let half_width_m = json_range(
                    s.get("half_width_m").ok_or_else(|| {
                        MissionDocError::out_of_range(
                            "/stance/half_width_m",
                            "<missing>",
                            "positive exact rational or [lo, hi]",
                            "Provide half_width_m such as [\"1/6\", \"3/10\"]",
                        )
                    })?,
                    "/stance/half_width_m",
                )?;
                let center_shift_x_m = match s.get("center_shift_x_m") {
                    Some(v) => json_range(v, "/stance/center_shift_x_m")?,
                    None => ParamRange::point(Ratio::zero()),
                };
                let weight_newton = json_ratio(
                    s.get("weight_newton").ok_or_else(|| {
                        MissionDocError::out_of_range(
                            "/stance/weight_newton",
                            "<missing>",
                            "positive exact rational",
                            "Provide weight_newton > 0",
                        )
                    })?,
                    "/stance/weight_newton",
                )?;
                let capacities_newton =
                    json_ratio_array4(s.get("capacities_newton"), "/stance/capacities_newton")?;
                let force_floors_newton =
                    json_ratio_array4(s.get("force_floors_newton"), "/stance/force_floors_newton")?;
                let load_px = json_ratio_pair(s.get("load_px"), "/stance/load_px")?;
                let load_py = json_ratio_pair(s.get("load_py"), "/stance/load_py")?;
                MissionBody::Stance(Box::new(StanceSpec {
                    model,
                    ports,
                    half_length_m,
                    half_width_m,
                    center_shift_x_m,
                    weight_newton,
                    capacities_newton,
                    force_floors_newton,
                    load_px,
                    load_py,
                }))
            }
        };

        let doc = Self {
            schema: schema.to_owned(),
            family,
            quantifiers,
            budget_steps,
            body,
        };
        doc.validate()?;
        Ok(doc)
    }
}

fn parse_bool_strict(val: &str, pointer: &str) -> Result<bool, MissionDocError> {
    match val {
        "true" | "1" | "yes" => Ok(true),
        "false" | "0" | "no" => Ok(false),
        other => Err(MissionDocError::out_of_range(
            pointer,
            other,
            "true | false",
            format!(
                "Pass --set {}=true or false",
                pointer.trim_start_matches('/')
            ),
        )),
    }
}

fn parse_four_or_scalar(val: &str, pointer: &str) -> Result<[Ratio; 4], MissionDocError> {
    if val.contains(',') {
        let parts: Vec<&str> = val.split(',').collect();
        if parts.len() != 4 {
            return Err(MissionDocError::out_of_range(
                pointer,
                val,
                "1 scalar or 4 comma-separated exact rationals",
                "Pass one value (e.g. 160) or four comma-separated values (e.g. 160,160,160,160)",
            ));
        }
        let mut out = [Ratio::zero(); 4];
        for (slot, part) in out.iter_mut().zip(parts) {
            *slot = parse_ratio(part)
                .map_err(|e| MissionDocError::from_rat(pointer, e, "Use exact rationals"))?;
        }
        Ok(out)
    } else {
        let v = parse_ratio(val)
            .map_err(|e| MissionDocError::from_rat(pointer, e, "Use an exact rational"))?;
        Ok([v; 4])
    }
}

fn req_str<'a>(obj: &'a Json<'a>, key: &str, pointer: &str) -> Result<&'a str, MissionDocError> {
    obj.get(key).and_then(|v| v.as_str()).ok_or_else(|| {
        MissionDocError::out_of_range(
            pointer,
            "<missing or non-string>",
            "non-empty string",
            "Create a valid mission document with `frob mission new`",
        )
    })
}

fn json_ratio(v: &Json<'_>, pointer: &str) -> Result<Ratio, MissionDocError> {
    if let Some(s) = v.as_str() {
        return parse_ratio(s)
            .map_err(|e| MissionDocError::from_rat(pointer, e, "Use exact rational string p/q"));
    }
    if let Some(n) = v.as_num_lexeme() {
        if n.contains(['.', 'e', 'E']) {
            return Err(MissionDocError::out_of_range(
                pointer,
                n,
                "exact rational string \"p/q\" or integer (floating-point literals forbidden)",
                "Encode exact rationals as strings such as \"3/14\" or \"1/4\"",
            ));
        }
        return parse_ratio(n)
            .map_err(|e| MissionDocError::from_rat(pointer, e, "Use exact rational string p/q"));
    }
    Err(MissionDocError::out_of_range(
        pointer,
        "<non-rational>",
        "exact rational string \"p/q\" or integer",
        "Encode exact rationals as strings such as \"3/14\"",
    ))
}

fn json_range(v: &Json<'_>, pointer: &str) -> Result<ParamRange, MissionDocError> {
    if let Some(arr) = v.as_array() {
        if arr.len() != 2 {
            return Err(MissionDocError::out_of_range(
                pointer,
                format!("array len={}", arr.len()),
                "[lo, hi] exact rational range",
                "Use a 2-element [lo, hi] range",
            ));
        }
        let lo = json_ratio(&arr[0], &format!("{pointer}/0"))?;
        let hi = json_ratio(&arr[1], &format!("{pointer}/1"))?;
        return ParamRange::new(lo, hi, pointer);
    }
    if let Some(obj) = v.as_object() {
        let _ = obj;
        let lo = json_ratio(
            v.get("lo").ok_or_else(|| {
                MissionDocError::out_of_range(
                    format!("{pointer}/lo"),
                    "<missing>",
                    "exact rational",
                    "Provide lo and hi endpoints",
                )
            })?,
            &format!("{pointer}/lo"),
        )?;
        let hi = json_ratio(
            v.get("hi").ok_or_else(|| {
                MissionDocError::out_of_range(
                    format!("{pointer}/hi"),
                    "<missing>",
                    "exact rational",
                    "Provide lo and hi endpoints",
                )
            })?,
            &format!("{pointer}/hi"),
        )?;
        return ParamRange::new(lo, hi, pointer);
    }
    let pt = json_ratio(v, pointer)?;
    Ok(ParamRange::point(pt))
}

fn json_ratio_array4(
    v: Option<&frob_core::json::Spanned<'_>>,
    pointer: &str,
) -> Result<[Ratio; 4], MissionDocError> {
    let arr = v.and_then(|x| x.as_array()).ok_or_else(|| {
        MissionDocError::out_of_range(
            pointer,
            "<missing>",
            "array of 4 exact rationals",
            "Provide 4 rational values",
        )
    })?;
    if arr.len() != 4 {
        return Err(MissionDocError::out_of_range(
            pointer,
            format!("len={}", arr.len()),
            "array of 4 exact rationals",
            "Provide exactly 4 rational values",
        ));
    }
    let mut out = [Ratio::zero(); 4];
    for (i, item) in arr.iter().enumerate() {
        out[i] = json_ratio(item, &format!("{pointer}/{i}"))?;
    }
    Ok(out)
}

fn json_ratio_pair(
    v: Option<&frob_core::json::Spanned<'_>>,
    pointer: &str,
) -> Result<[Ratio; 2], MissionDocError> {
    let arr = v.and_then(|x| x.as_array()).ok_or_else(|| {
        MissionDocError::out_of_range(
            pointer,
            "<missing>",
            "[lo, hi] exact rational pair",
            "Provide [lo, hi]",
        )
    })?;
    if arr.len() != 2 {
        return Err(MissionDocError::out_of_range(
            pointer,
            format!("len={}", arr.len()),
            "[lo, hi] exact rational pair",
            "Provide [lo, hi]",
        ));
    }
    Ok([
        json_ratio(&arr[0], &format!("{pointer}/0"))?,
        json_ratio(&arr[1], &format!("{pointer}/1"))?,
    ])
}

fn write_ratio(r: Ratio, out: Value<'_>) -> Result<(), CanonError> {
    out.rational_slash(
        &CanonInt::from_i128(r.numer()),
        &CanonInt::from_u128(r.denom()),
    )
}

fn write_range(range: ParamRange, out: Value<'_>) -> Result<(), CanonError> {
    out.array(|arr| {
        arr.push(|v| write_ratio(range.lo, v))?;
        arr.push(|v| write_ratio(range.hi, v))
    })
}
