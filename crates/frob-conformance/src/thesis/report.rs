#![deny(unsafe_code)]

//! Phase-ledger reader and canonical ceiling report (`N00-17`, step 4).
//!
//! Reads a flat phase ledger (`frob.thesis.phase-ledger/1`), verifies that the integer
//! microsecond phases sum strictly to `wall_clock_us`, computes all nine thesis ceilings
//! exclusively through [`crate::thesis::calc`], names each ceiling's binding quantity,
//! labels the ledger `published` or `measured`, and emits canonical D0 JSON
//! (`frob.thesis.ceilings.report/1`).

use std::collections::BTreeMap;
use std::fmt;
use std::fs;
use std::path::Path;

use frob_cert::blake3;
use frob_core::canon::{self, CanonError, Canonical, CanonicalBytes, Value as CanonValue};
use frob_core::json::{self, Json, Limits, Spanned};

use crate::thesis::calc::{
    Q, Speedup, ThesisRefusal, completion_cap, compute_per_decision, cycle_ratio,
    format_decimal_rounded, general_bound, max_trained_fraction, max_trained_fraction_note,
    paired_gain, pruning_cap, q_int, q_ratio, q_ratio_u64, q_u64, residual_ceiling,
    step_share_ceiling, turn_cap,
};

/// Schema identifier of an input thesis phase ledger.
pub const LEDGER_SCHEMA: &str = "frob.thesis.phase-ledger/1";
/// Schema identifier of a single-ledger ceilings report.
pub const CEILINGS_REPORT_SCHEMA: &str = "frob.thesis.ceilings.report/1";
/// Schema identifier of a side-by-side `published` vs `measured` report.
pub const SIDE_BY_SIDE_SCHEMA: &str = "frob.thesis.ceilings.comparison/1";

/// Stable refusal code when a ledger's phases do not sum to `wall_clock_us`.
pub const CODE_PHASE_SUM_MISMATCH: &str = "thesis.ledger-phase-sum-mismatch";
/// Stable refusal code for malformed ledger JSON or missing required fields.
pub const CODE_LEDGER_INVALID: &str = "thesis.ledger-invalid";

/// Provenance label distinguishing published plan figures from a measured ledger.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LedgerLabel {
    /// Published incumbent figures (may not be cited as a denominator once a measured ledger exists).
    Published,
    /// Measured ledger (real or `synthetic` fixture).
    Measured,
}

impl LedgerLabel {
    /// Canonical lowercase label string.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Published => "published",
            Self::Measured => "measured",
        }
    }

    fn parse(raw: &str) -> Option<Self> {
        match raw {
            "published" => Some(Self::Published),
            "measured" => Some(Self::Measured),
            _ => None,
        }
    }
}

/// Role of one timed phase inside a [`PhaseLedger`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PhaseRole {
    /// Environment / physics step phase (drives `step_share_ceiling`).
    Step,
    /// Unremovable residual phase untouched by the solver (drives `residual_ceiling`).
    Untouched,
    /// All other timed phases (learner update, orchestration, etc.).
    Other,
}

impl PhaseRole {
    fn parse(raw: &str) -> Option<Self> {
        match raw {
            "step" => Some(Self::Step),
            "untouched" => Some(Self::Untouched),
            "other" => Some(Self::Other),
            _ => None,
        }
    }
}

/// One timed phase row inside a flat phase ledger.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PhaseEntry {
    pub name: String,
    pub duration_us: u64,
    pub role: PhaseRole,
}

/// Exact non-negative rational encoded in JSON as `{ "num": <int>, "den": <int> }`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RatioInput {
    pub num: i64,
    pub den: i64,
}

impl RatioInput {
    fn to_q(&self, field: &str) -> Result<Q, ReportError> {
        q_ratio(self.num, self.den)
            .map_err(|e| ReportError::InvalidLedger(format!("invalid rational for `{field}`: {e}")))
    }
}

/// Parsed flat phase ledger (`frob.thesis.phase-ledger/1`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PhaseLedger {
    pub label: LedgerLabel,
    pub fixture_kind: String,
    pub wall_clock_us: u64,
    pub phases: Vec<PhaseEntry>,
    pub unfinished_share: RatioInput,
    pub incumbent_cycle_s: u64,
    pub our_cycle_s: u64,
    pub training_s: u64,
    pub agent_latency_s: u64,
    pub c_inc_gpu_s: u64,
    pub cheap_gpu_s: u64,
    pub c_train_gpu_s: u64,
    pub trained_fraction: RatioInput,
    pub general_f: RatioInput,
    pub general_r: Option<RatioInput>,
    pub general_h: RatioInput,
    pub pruning_p: RatioInput,
    pub paired_rho: RatioInput,
    pub blake3_hex: String,
}

/// Errors returned while loading a phase ledger or computing a ceiling report.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ReportError {
    /// I/O error reading a ledger file.
    Io(String),
    /// Malformed JSON, wrong schema, or missing/invalid field.
    InvalidLedger(String),
    /// Sum of phase durations in integer microseconds did not equal `wall_clock_us`.
    PhaseSumMismatch {
        wall_clock_us: u64,
        phase_sum_us: u64,
    },
    /// Underlying calculator refused an out-of-domain input.
    Calculator(ThesisRefusal),
    /// Canonical JSON encoding failure.
    Canon(String),
}

impl ReportError {
    /// Stable refusal code for structured logging and CLI reporting.
    #[must_use]
    pub fn code(&self) -> &'static str {
        match self {
            Self::Io(_) | Self::InvalidLedger(_) | Self::Canon(_) => CODE_LEDGER_INVALID,
            Self::PhaseSumMismatch { .. } => CODE_PHASE_SUM_MISMATCH,
            Self::Calculator(r) => r.code,
        }
    }
}

impl fmt::Display for ReportError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io(msg) => write!(f, "[{CODE_LEDGER_INVALID}] io error: {msg}"),
            Self::InvalidLedger(msg) => write!(f, "[{CODE_LEDGER_INVALID}] {msg}"),
            Self::PhaseSumMismatch {
                wall_clock_us,
                phase_sum_us,
            } => write!(
                f,
                "[{CODE_PHASE_SUM_MISMATCH}] phase durations sum to {phase_sum_us} us, \
                 which does not equal declared wall_clock_us {wall_clock_us} us"
            ),
            Self::Calculator(r) => write!(f, "{r}"),
            Self::Canon(msg) => write!(f, "[{CODE_LEDGER_INVALID}] canonical JSON error: {msg}"),
        }
    }
}

impl std::error::Error for ReportError {}

impl From<ThesisRefusal> for ReportError {
    fn from(value: ThesisRefusal) -> Self {
        Self::Calculator(value)
    }
}

impl From<CanonError> for ReportError {
    fn from(value: CanonError) -> Self {
        Self::Canon(value.to_string())
    }
}

/// One labelled input parameter recorded beside a computed ceiling.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CeilingInput {
    pub name: String,
    pub unit: String,
    pub value: String,
}

/// One evaluated thesis ceiling entry inside [`ThesisCeilingsReport`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CeilingEntry {
    pub calculator: String,
    pub binding_quantity: String,
    pub inputs: Vec<CeilingInput>,
    pub rational: Q,
    pub decimal: String,
    pub tenfold_unreachable_in_this_stage: Option<bool>,
    pub note: String,
}

/// Exact `max_trained_fraction` summary at goal `10` for the ledger's compute parameters.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MaxTrainedSummary {
    pub goal: Q,
    pub fraction: Option<Q>,
    pub decimal_pct: Option<String>,
    pub note: &'static str,
}

/// Complete deterministic report of all nine thesis ceilings on one phase ledger.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ThesisCeilingsReport {
    pub label: LedgerLabel,
    pub fixture_kind: String,
    pub ledger_blake3: String,
    pub wall_clock_us: u64,
    pub phase_sum_us: u64,
    pub denominator_notice: String,
    pub binding_ceiling: String,
    pub binding_quantity: String,
    pub max_trained_fraction: MaxTrainedSummary,
    pub ceilings: Vec<CeilingEntry>,
}

/// Side-by-side comparison of a `published` ledger report and a `measured` ledger report.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SideBySideReport {
    pub denominator_policy: String,
    pub published: ThesisCeilingsReport,
    pub measured: ThesisCeilingsReport,
}

impl PhaseLedger {
    /// Parse a phase ledger from raw UTF-8 JSON bytes and validate phase sum == `wall_clock_us`.
    pub fn parse_bytes(bytes: &[u8]) -> Result<Self, ReportError> {
        let digest = blake3::hash_hex(bytes);
        let admitted = json::admit(bytes, &Limits::default())
            .map_err(|e| ReportError::InvalidLedger(format!("JSON admission failed: {e}")))?;
        let root = obj_map(admitted.root(), "root")?;

        let schema = req_str(&root, "schema")?;
        if schema != LEDGER_SCHEMA {
            return Err(ReportError::InvalidLedger(format!(
                "expected schema `{LEDGER_SCHEMA}`, got `{schema}`"
            )));
        }
        let fixture_kind = req_str(&root, "fixture_kind")?.to_owned();
        let label_raw = req_str(&root, "label")?;
        let label = LedgerLabel::parse(label_raw).ok_or_else(|| {
            ReportError::InvalidLedger(format!(
                "label must be `published` or `measured`, got `{label_raw}`"
            ))
        })?;
        let wall_clock_us = req_u64(&root, "wall_clock_us")?;
        if wall_clock_us == 0 {
            return Err(ReportError::InvalidLedger(
                "wall_clock_us must be strictly positive".to_owned(),
            ));
        }

        let phases_val = root
            .get("phases")
            .and_then(|s| s.value.as_array())
            .ok_or_else(|| ReportError::InvalidLedger("missing array `phases`".to_owned()))?;
        if phases_val.is_empty() {
            return Err(ReportError::InvalidLedger(
                "`phases` must be non-empty".to_owned(),
            ));
        }
        let mut phases = Vec::with_capacity(phases_val.len());
        let mut phase_sum_us: u64 = 0;
        for (i, item) in phases_val.iter().enumerate() {
            let item_map = obj_map(item, &format!("phases[{i}]"))?;
            let name = req_str(&item_map, "name")
                .map_err(|e| ReportError::InvalidLedger(format!("phases[{i}]: {e}")))?
                .to_owned();
            let duration_us = req_u64(&item_map, "duration_us")
                .map_err(|e| ReportError::InvalidLedger(format!("phases[{i}]: {e}")))?;
            let role_raw = req_str(&item_map, "role")
                .map_err(|e| ReportError::InvalidLedger(format!("phases[{i}]: {e}")))?;
            let role = PhaseRole::parse(role_raw).ok_or_else(|| {
                ReportError::InvalidLedger(format!(
                    "phases[{i}].role must be `step`, `untouched`, or `other`, got `{role_raw}`"
                ))
            })?;
            phase_sum_us = phase_sum_us.checked_add(duration_us).ok_or_else(|| {
                ReportError::InvalidLedger("phase duration sum overflowed u64".to_owned())
            })?;
            phases.push(PhaseEntry {
                name,
                duration_us,
                role,
            });
        }

        if phase_sum_us != wall_clock_us {
            return Err(ReportError::PhaseSumMismatch {
                wall_clock_us,
                phase_sum_us,
            });
        }

        let general_r = match root.get("general_r") {
            Some(v) if v.value.as_str() == Some("infinite") => None,
            Some(_) => Some(req_ratio(&root, "general_r")?),
            None => {
                return Err(ReportError::InvalidLedger(
                    "missing field `general_r` (rational object or \"infinite\")".to_owned(),
                ));
            }
        };

        Ok(Self {
            label,
            fixture_kind,
            wall_clock_us,
            phases,
            unfinished_share: req_ratio(&root, "unfinished_share")?,
            incumbent_cycle_s: req_u64(&root, "incumbent_cycle_s")?,
            our_cycle_s: req_u64(&root, "our_cycle_s")?,
            training_s: req_u64(&root, "training_s")?,
            agent_latency_s: req_u64(&root, "agent_latency_s")?,
            c_inc_gpu_s: req_u64(&root, "c_inc_gpu_s")?,
            cheap_gpu_s: req_u64(&root, "cheap_gpu_s")?,
            c_train_gpu_s: req_u64(&root, "c_train_gpu_s")?,
            trained_fraction: req_ratio(&root, "trained_fraction")?,
            general_f: req_ratio(&root, "general_f")?,
            general_r,
            general_h: req_ratio(&root, "general_h")?,
            pruning_p: req_ratio(&root, "pruning_p")?,
            paired_rho: req_ratio(&root, "paired_rho")?,
            blake3_hex: digest,
        })
    }

    /// Load and validate a phase ledger file from disk.
    pub fn load_file(path: &Path) -> Result<Self, ReportError> {
        let bytes =
            fs::read(path).map_err(|e| ReportError::Io(format!("read {}: {e}", path.display())))?;
        Self::parse_bytes(&bytes)
    }
}

/// Evaluate all nine thesis ceilings on a validated [`PhaseLedger`].
pub fn ceilings(ledger: &PhaseLedger) -> Result<ThesisCeilingsReport, ReportError> {
    let mut phase_sum_us: u64 = 0;
    let mut step_us: u64 = 0;
    let mut untouched_us: u64 = 0;
    for p in &ledger.phases {
        phase_sum_us = phase_sum_us
            .checked_add(p.duration_us)
            .ok_or_else(|| ReportError::InvalidLedger("phase sum overflow".to_owned()))?;
        match p.role {
            PhaseRole::Step => {
                step_us = step_us
                    .checked_add(p.duration_us)
                    .ok_or_else(|| ReportError::InvalidLedger("step phase overflow".to_owned()))?;
            }
            PhaseRole::Untouched => {
                untouched_us = untouched_us.checked_add(p.duration_us).ok_or_else(|| {
                    ReportError::InvalidLedger("untouched phase overflow".to_owned())
                })?;
            }
            PhaseRole::Other => {}
        }
    }
    if phase_sum_us != ledger.wall_clock_us {
        return Err(ReportError::PhaseSumMismatch {
            wall_clock_us: ledger.wall_clock_us,
            phase_sum_us,
        });
    }

    // 1. Completion cap
    let q_unfin = ledger.unfinished_share.to_q("unfinished_share")?;
    let c1 = completion_cap(&q_unfin)?;

    // 2. Engine step share
    let s_step = q_ratio_u64(step_us, ledger.wall_clock_us)?;
    let c2 = step_share_ceiling(&s_step)?;

    // 3. Design cycle ratio
    let inc_cyc = q_u64(ledger.incumbent_cycle_s)?;
    let our_cyc = q_u64(ledger.our_cycle_s)?;
    let c3 = cycle_ratio(&inc_cyc, &our_cyc)?;

    // 4. One design per agent turn
    let t_tr = q_u64(ledger.training_s)?;
    let t_ag = q_u64(ledger.agent_latency_s)?;
    let c4 = turn_cap(&t_tr, &t_ag)?;

    // 5. Compute per decision + max trained fraction at goal = 10
    let c_inc = q_u64(ledger.c_inc_gpu_s)?;
    let cheap = q_u64(ledger.cheap_gpu_s)?;
    let c_train = q_u64(ledger.c_train_gpu_s)?;
    let f_train = ledger.trained_fraction.to_q("trained_fraction")?;
    let c5 = compute_per_decision(&c_inc, &cheap, &c_train, &f_train)?;
    let goal_ten = q_int(10);
    let max_f = max_trained_fraction(&c_inc, &cheap, &c_train, &goal_ten)?;
    let max_f_note = max_trained_fraction_note(&max_f);
    let max_f_pct = max_f.as_ref().map(|v| {
        let hundred = q_int(100);
        match v.mul(&hundred) {
            Ok(p) => format_decimal_rounded(&p, 2),
            Err(_) => v.to_slash_string(),
        }
    });

    // 6. General bound
    let gen_f = ledger.general_f.to_q("general_f")?;
    let gen_h = ledger.general_h.to_q("general_h")?;
    let gen_r = match &ledger.general_r {
        None => Speedup::Infinite,
        Some(ri) => Speedup::Finite(ri.to_q("general_r")?),
    };
    let gen_r_str = match &gen_r {
        Speedup::Infinite => "infinite".to_owned(),
        Speedup::Finite(rv) => rv.to_slash_string(),
    };
    let c6 = general_bound(&gen_f, &gen_r, &gen_h)?;

    // 7. Unremovable cost (residual)
    let total_q = q_u64(ledger.wall_clock_us)?;
    let untouched_q = q_u64(untouched_us)?;
    let c7 = residual_ceiling(&total_q, &untouched_q)?;

    // 8. Pruning
    let p_prune = ledger.pruning_p.to_q("pruning_p")?;
    let c8 = pruning_cap(&p_prune)?;

    // 9. Paired tier correction
    let rho = ledger.paired_rho.to_q("paired_rho")?;
    let c9 = paired_gain(&rho)?;

    let entries = vec![
        CeilingEntry {
            calculator: "completion_cap".to_owned(),
            binding_quantity: "unfinished share".to_owned(),
            inputs: vec![CeilingInput {
                name: "q".to_owned(),
                unit: "fraction".to_owned(),
                value: q_unfin.to_slash_string(),
            }],
            decimal: format_decimal_rounded(&c1, 4),
            rational: c1,
            tenfold_unreachable_in_this_stage: None,
            note: "R <= 1/q".to_owned(),
        },
        CeilingEntry {
            calculator: "step_share_ceiling".to_owned(),
            binding_quantity: "step share".to_owned(),
            inputs: vec![
                CeilingInput {
                    name: "step_us".to_owned(),
                    unit: "us".to_owned(),
                    value: step_us.to_string(),
                },
                CeilingInput {
                    name: "wall_clock_us".to_owned(),
                    unit: "us".to_owned(),
                    value: ledger.wall_clock_us.to_string(),
                },
                CeilingInput {
                    name: "s".to_owned(),
                    unit: "fraction".to_owned(),
                    value: s_step.to_slash_string(),
                },
            ],
            decimal: format_decimal_rounded(&c2, 4),
            rational: c2,
            tenfold_unreachable_in_this_stage: None,
            note: "1/(1 - s)".to_owned(),
        },
        CeilingEntry {
            calculator: "cycle_ratio".to_owned(),
            binding_quantity: "design cycle".to_owned(),
            inputs: vec![
                CeilingInput {
                    name: "incumbent_cycle_s".to_owned(),
                    unit: "s".to_owned(),
                    value: ledger.incumbent_cycle_s.to_string(),
                },
                CeilingInput {
                    name: "our_cycle_s".to_owned(),
                    unit: "s".to_owned(),
                    value: ledger.our_cycle_s.to_string(),
                },
            ],
            decimal: format_decimal_rounded(&c3, 4),
            rational: c3,
            tenfold_unreachable_in_this_stage: None,
            note: "incumbent_cycle / our_cycle".to_owned(),
        },
        CeilingEntry {
            calculator: "turn_cap".to_owned(),
            binding_quantity: "agent latency".to_owned(),
            inputs: vec![
                CeilingInput {
                    name: "training_s".to_owned(),
                    unit: "s".to_owned(),
                    value: ledger.training_s.to_string(),
                },
                CeilingInput {
                    name: "agent_latency_s".to_owned(),
                    unit: "s".to_owned(),
                    value: ledger.agent_latency_s.to_string(),
                },
            ],
            decimal: format_decimal_rounded(&c4, 4),
            rational: c4,
            tenfold_unreachable_in_this_stage: None,
            note: "(T_tr + t) / t".to_owned(),
        },
        CeilingEntry {
            calculator: "compute_per_decision".to_owned(),
            binding_quantity: "cheap rung".to_owned(),
            inputs: vec![
                CeilingInput {
                    name: "c_inc_gpu_s".to_owned(),
                    unit: "GPU-s".to_owned(),
                    value: ledger.c_inc_gpu_s.to_string(),
                },
                CeilingInput {
                    name: "cheap_gpu_s".to_owned(),
                    unit: "GPU-s".to_owned(),
                    value: ledger.cheap_gpu_s.to_string(),
                },
                CeilingInput {
                    name: "c_train_gpu_s".to_owned(),
                    unit: "GPU-s".to_owned(),
                    value: ledger.c_train_gpu_s.to_string(),
                },
                CeilingInput {
                    name: "f".to_owned(),
                    unit: "fraction".to_owned(),
                    value: f_train.to_slash_string(),
                },
            ],
            decimal: format_decimal_rounded(&c5, 4),
            rational: c5,
            tenfold_unreachable_in_this_stage: None,
            note: format!("C / (c + c_T*f); goal 10x max_f: {max_f_note}"),
        },
        CeilingEntry {
            calculator: "general_bound".to_owned(),
            binding_quantity: "unremovable fraction".to_owned(),
            inputs: vec![
                CeilingInput {
                    name: "f".to_owned(),
                    unit: "fraction".to_owned(),
                    value: gen_f.to_slash_string(),
                },
                CeilingInput {
                    name: "r".to_owned(),
                    unit: "ratio".to_owned(),
                    value: gen_r_str,
                },
                CeilingInput {
                    name: "h".to_owned(),
                    unit: "fraction".to_owned(),
                    value: gen_h.to_slash_string(),
                },
            ],
            decimal: format_decimal_rounded(&c6.ceiling, 4),
            rational: c6.ceiling,
            tenfold_unreachable_in_this_stage: Some(c6.tenfold_unreachable_in_this_stage),
            note: format!(
                "u = 1 - f + h = {} ({})",
                c6.unremovable.to_slash_string(),
                format_decimal_rounded(&c6.unremovable, 4)
            ),
        },
        CeilingEntry {
            calculator: "residual_ceiling".to_owned(),
            binding_quantity: "untouched residual".to_owned(),
            inputs: vec![
                CeilingInput {
                    name: "wall_clock_us".to_owned(),
                    unit: "us".to_owned(),
                    value: ledger.wall_clock_us.to_string(),
                },
                CeilingInput {
                    name: "untouched_us".to_owned(),
                    unit: "us".to_owned(),
                    value: untouched_us.to_string(),
                },
            ],
            decimal: format_decimal_rounded(&c7, 4),
            rational: c7,
            tenfold_unreachable_in_this_stage: None,
            note: "total / untouched".to_owned(),
        },
        CeilingEntry {
            calculator: "pruning_cap".to_owned(),
            binding_quantity: "trivial-failure share".to_owned(),
            inputs: vec![CeilingInput {
                name: "p".to_owned(),
                unit: "fraction".to_owned(),
                value: p_prune.to_slash_string(),
            }],
            decimal: format_decimal_rounded(&c8, 4),
            rational: c8,
            tenfold_unreachable_in_this_stage: None,
            note: "1/(1 - p)".to_owned(),
        },
        CeilingEntry {
            calculator: "paired_gain".to_owned(),
            binding_quantity: "tier correlation".to_owned(),
            inputs: vec![CeilingInput {
                name: "rho".to_owned(),
                unit: "correlation".to_owned(),
                value: rho.to_slash_string(),
            }],
            decimal: format_decimal_rounded(&c9, 4),
            rational: c9,
            tenfold_unreachable_in_this_stage: None,
            note: "1/(1 - rho^2)".to_owned(),
        },
    ];

    let mut binding_idx = 0usize;
    for (idx, entry) in entries.iter().enumerate().skip(1) {
        if entry.rational < entries[binding_idx].rational {
            binding_idx = idx;
        }
    }
    let binding_ceiling = entries[binding_idx].calculator.clone();
    let binding_quantity = entries[binding_idx].binding_quantity.clone();

    let denominator_notice = match ledger.label {
        LedgerLabel::Published => {
            "computed from published figures; may not be cited as a denominator once a measured ledger exists".to_owned()
        }
        LedgerLabel::Measured => {
            format!("computed from measured ledger (fixture_kind={})", ledger.fixture_kind)
        }
    };

    Ok(ThesisCeilingsReport {
        label: ledger.label,
        fixture_kind: ledger.fixture_kind.clone(),
        ledger_blake3: ledger.blake3_hex.clone(),
        wall_clock_us: ledger.wall_clock_us,
        phase_sum_us,
        denominator_notice,
        binding_ceiling,
        binding_quantity,
        max_trained_fraction: MaxTrainedSummary {
            goal: goal_ten,
            fraction: max_f,
            decimal_pct: max_f_pct,
            note: max_f_note,
        },
        ceilings: entries,
    })
}

/// Load a phase ledger from `path` and compute its [`ThesisCeilingsReport`].
pub fn ceilings_from_path(path: &Path) -> Result<ThesisCeilingsReport, ReportError> {
    let ledger = PhaseLedger::load_file(path)?;
    ceilings(&ledger)
}

/// Evaluate a `published` ledger and a `measured` ledger side by side (`N00-17` AC3).
pub fn ceilings_side_by_side(
    published_path: &Path,
    measured_path: &Path,
) -> Result<SideBySideReport, ReportError> {
    let pub_ledger = PhaseLedger::load_file(published_path)?;
    if pub_ledger.label != LedgerLabel::Published {
        return Err(ReportError::InvalidLedger(format!(
            "published ledger {} must carry label `published`, got `{}`",
            published_path.display(),
            pub_ledger.label.as_str()
        )));
    }
    let meas_ledger = PhaseLedger::load_file(measured_path)?;
    if meas_ledger.label != LedgerLabel::Measured {
        return Err(ReportError::InvalidLedger(format!(
            "measured ledger {} must carry label `measured`, got `{}`",
            measured_path.display(),
            meas_ledger.label.as_str()
        )));
    }
    let published = ceilings(&pub_ledger)?;
    let measured = ceilings(&meas_ledger)?;
    Ok(SideBySideReport {
        denominator_policy:
            "measured ledger supersedes published figures as denominator once recorded".to_owned(),
        published,
        measured,
    })
}

impl ThesisCeilingsReport {
    /// Render canonical D0 JSON bytes (`frob.thesis.ceilings.report/1`).
    pub fn to_canonical_json(&self) -> Result<CanonicalBytes, ReportError> {
        Ok(canon::to_canonical(self)?)
    }

    /// Render a concise human-readable text table.
    #[must_use]
    pub fn to_human_table(&self) -> String {
        let mut out = format!(
            "Thesis ceilings ({}, fixture_kind={}, ledger_blake3={})\n\
             wall_clock_us={} phase_sum_us={} binding={} ({})\n\
             notice: {}\n",
            self.label.as_str(),
            self.fixture_kind,
            self.ledger_blake3,
            self.wall_clock_us,
            self.phase_sum_us,
            self.binding_ceiling,
            self.binding_quantity,
            self.denominator_notice
        );
        for c in &self.ceilings {
            out.push_str(&format!(
                "  {:<22} {:<22} exact={:<12} dec={:<10} ({})\n",
                c.calculator,
                c.binding_quantity,
                c.rational.to_slash_string(),
                c.decimal,
                c.note
            ));
        }
        out
    }
}

impl SideBySideReport {
    /// Render canonical D0 JSON bytes (`frob.thesis.ceilings.comparison/1`).
    pub fn to_canonical_json(&self) -> Result<CanonicalBytes, ReportError> {
        Ok(canon::to_canonical(self)?)
    }

    /// Render a side-by-side text table comparing `published` and `measured`.
    #[must_use]
    pub fn to_human_table(&self) -> String {
        let mut out = format!(
            "Thesis ceilings side-by-side (published vs measured)\n\
             policy: {}\n\
             {:<22} {:<22} {:<22} {:<22}\n",
            self.denominator_policy, "calculator", "binding_quantity", "published", "measured"
        );
        for (p, m) in self
            .published
            .ceilings
            .iter()
            .zip(self.measured.ceilings.iter())
        {
            out.push_str(&format!(
                "{:<22} {:<22} {:<22} {:<22}\n",
                p.calculator,
                p.binding_quantity,
                format!("{} ({})", p.rational.to_slash_string(), p.decimal),
                format!("{} ({})", m.rational.to_slash_string(), m.decimal),
            ));
        }
        out
    }
}

impl Canonical for ThesisCeilingsReport {
    fn write(&self, w: CanonValue<'_>) -> Result<(), CanonError> {
        w.object(|o| {
            o.str("binding_ceiling", &self.binding_ceiling)?;
            o.str("binding_quantity", &self.binding_quantity)?;
            o.array("ceilings", |arr| {
                for entry in &self.ceilings {
                    arr.push_object(|eo| {
                        eo.str("binding_quantity", &entry.binding_quantity)?;
                        eo.str("calculator", &entry.calculator)?;
                        eo.str("decimal", &entry.decimal)?;
                        eo.array("inputs", |iarr| {
                            for inp in &entry.inputs {
                                iarr.push_object(|io| {
                                    io.str("name", &inp.name)?;
                                    io.str("unit", &inp.unit)?;
                                    io.str("value", &inp.value)?;
                                    Ok(())
                                })?;
                            }
                            Ok(())
                        })?;
                        eo.str("note", &entry.note)?;
                        eo.str("rational", &entry.rational.to_slash_string())?;
                        if let Some(unr) = entry.tenfold_unreachable_in_this_stage {
                            eo.bool("tenfold_unreachable_in_this_stage", unr)?;
                        }
                        Ok(())
                    })?;
                }
                Ok(())
            })?;
            o.str("denominator_notice", &self.denominator_notice)?;
            o.str("fixture_kind", &self.fixture_kind)?;
            o.str("label", self.label.as_str())?;
            o.str("ledger_blake3", &self.ledger_blake3)?;
            o.object("max_trained_fraction", |mo| {
                match &self.max_trained_fraction.decimal_pct {
                    Some(pct) => mo.str("decimal_pct", pct)?,
                    None => mo.null("decimal_pct")?,
                }
                match &self.max_trained_fraction.fraction {
                    Some(f) => mo.str("exact", &f.to_slash_string())?,
                    None => mo.null("exact")?,
                }
                mo.str("goal", &self.max_trained_fraction.goal.to_slash_string())?;
                mo.str("note", self.max_trained_fraction.note)?;
                Ok(())
            })?;
            o.int53(
                "phase_sum_us",
                i64::try_from(self.phase_sum_us)
                    .map_err(|_| CanonError::Int53OutOfRange { value: i64::MAX })?,
            )?;
            o.str("schema", CEILINGS_REPORT_SCHEMA)?;
            o.int53(
                "wall_clock_us",
                i64::try_from(self.wall_clock_us)
                    .map_err(|_| CanonError::Int53OutOfRange { value: i64::MAX })?,
            )?;
            Ok(())
        })
    }
}

impl Canonical for SideBySideReport {
    fn write(&self, w: CanonValue<'_>) -> Result<(), CanonError> {
        w.object(|o| {
            o.str("denominator_policy", &self.denominator_policy)?;
            o.member_term("measured", &self.measured)?;
            o.member_term("published", &self.published)?;
            o.str("schema", SIDE_BY_SIDE_SCHEMA)?;
            Ok(())
        })
    }
}

fn obj_map<'a>(
    node: &'a Spanned<'a>,
    label: &str,
) -> Result<BTreeMap<&'a str, &'a Spanned<'a>>, ReportError> {
    let members = node
        .value
        .as_object()
        .ok_or_else(|| ReportError::InvalidLedger(format!("expected JSON object at `{label}`")))?;
    let mut map = BTreeMap::new();
    for m in members {
        map.insert(m.name.as_str(), &m.value);
    }
    Ok(map)
}

fn req_str<'a>(
    obj: &BTreeMap<&'a str, &'a Spanned<'a>>,
    key: &str,
) -> Result<&'a str, ReportError> {
    obj.get(key)
        .and_then(|s| s.value.as_str())
        .ok_or_else(|| ReportError::InvalidLedger(format!("missing string field `{key}`")))
}

fn req_i64(obj: &BTreeMap<&str, &Spanned<'_>>, key: &str) -> Result<i64, ReportError> {
    let v = obj
        .get(key)
        .ok_or_else(|| ReportError::InvalidLedger(format!("missing integer field `{key}`")))?;
    if !matches!(v.value, Json::Num(_)) {
        return Err(ReportError::InvalidLedger(format!(
            "field `{key}` must be an exact integer"
        )));
    }
    v.as_int53()
        .map_err(|_| ReportError::InvalidLedger(format!("field `{key}` must be an exact integer")))
}

fn req_u64(obj: &BTreeMap<&str, &Spanned<'_>>, key: &str) -> Result<u64, ReportError> {
    let raw = req_i64(obj, key)?;
    u64::try_from(raw).map_err(|_| {
        ReportError::InvalidLedger(format!("field `{key}` must be non-negative, got {raw}"))
    })
}

fn req_ratio(obj: &BTreeMap<&str, &Spanned<'_>>, key: &str) -> Result<RatioInput, ReportError> {
    let sub = obj.get(key).ok_or_else(|| {
        ReportError::InvalidLedger(format!("missing rational object field `{key}`"))
    })?;
    let sub_map = obj_map(sub, key)?;
    let num = req_i64(&sub_map, "num")
        .map_err(|_| ReportError::InvalidLedger(format!("`{key}.num` must be an exact integer")))?;
    let den = req_i64(&sub_map, "den")
        .map_err(|_| ReportError::InvalidLedger(format!("`{key}.den` must be an exact integer")))?;
    Ok(RatioInput { num, den })
}
