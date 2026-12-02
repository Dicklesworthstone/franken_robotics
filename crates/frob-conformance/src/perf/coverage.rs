//! Referee and `batch-cpu` coverage arithmetic and capacity-claim checking (`N36p1-02`,
//! §36.9, §16.11, KA-821, CX-383).
//!
//! Pure exact rational arithmetic over [`frob_core::perf::units::ExactRational`],
//! [`frob_core::perf::units::Decimation`], [`frob_core::perf::units::Rational`], and
//! [`frob_core::perf::units::Rate`]. Determinism class D0; zero `unsafe`; prints nothing
//! (rule L-7).
//!
//! Core formulas:
//! - Device simulated throughput: `W_dev = T · h` world-seconds per wall second, where `T`
//!   is in `world-steps/s` and `h` is the physics step in seconds.
//! - Referee coverage share: `share(c, ρ, T, h) = (c · ρ) / (T · h)`.
//! - `batch-cpu` shadow share (same `h`): `shadow_share_cpu(T_cpu, T_dev) = T_cpu / T_dev`.

#![forbid(unsafe_code)]

use std::fmt;

use frob_core::canon::{self, CanonError, Canonical, Value as CanonValue};
use frob_core::id::CanonicalBytes;
use frob_core::json::{self, Limits};
use frob_core::perf::units::{
    Decimation, ExactRational, Inclusion, Rate, RateUnit, Rational, Settings, StepCounts,
    StepScope, StepUnit,
};

/// Path to the planted CX-383 negative-control fixture (`full-referee-coverage-claim`).
pub const FULL_REFEREE_COVERAGE_CLAIM_FIXTURE: &str =
    "crates/frob-conformance/fixtures/perf/full-referee-coverage-claim.json";

/// Canonical finding identifier raised by [`check_claim`] when a claimed coverage share
/// exceeds the referee's exact capacity `share(c, ρ, T, h)` (`N36p1-02`, CX-383).
pub const FINDING_COVERAGE_CLAIM_EXCEEDS_CAPACITY: &str = "coverage-claim-exceeds-capacity";

/// Errors arising when constructing coverage inputs or evaluating coverage formulas.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CoverageError {
    /// Zero referee cores.
    ZeroCores,
    /// Non-positive or invalid real-time factor `rho`.
    InvalidRho(String),
    /// Non-positive or invalid device rate `T`.
    InvalidRate(String),
    /// Missing decimation or step size on a rate (ADR-PERF-02).
    MissingUnitMetadata(String),
    /// Step sizes `h` differ across rates passed to [`shadow_share_cpu`].
    MismatchedStepSize { cpu_h: Rational, device_h: Rational },
    /// Numeric parsing failure on a rational/decimal string.
    ParseNumber { field: String, reason: String },
    /// Exact rational overflow or arithmetic error.
    Arithmetic(String),
    /// JSON schema or field error when loading a coverage record.
    RecordParse(String),
}

impl fmt::Display for CoverageError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::ZeroCores => write!(f, "referee core count must be >= 1"),
            Self::InvalidRho(msg) => write!(f, "invalid real-time factor rho: {msg}"),
            Self::InvalidRate(msg) => write!(f, "invalid rate: {msg}"),
            Self::MissingUnitMetadata(msg) => write!(f, "missing unit metadata: {msg}"),
            Self::MismatchedStepSize { cpu_h, device_h } => write!(
                f,
                "shadow_share_cpu requires matching step size h: cpu h={cpu_h}, device h={device_h}"
            ),
            Self::ParseNumber { field, reason } => {
                write!(f, "invalid numeric value for `{field}`: {reason}")
            }
            Self::Arithmetic(msg) => write!(f, "exact rational arithmetic error: {msg}"),
            Self::RecordParse(msg) => write!(f, "coverage record parse error: {msg}"),
        }
    }
}

impl std::error::Error for CoverageError {}

/// Typed world-step rate carrying its mandatory [`Decimation`] and physics step [`Rational`]
/// `h` (seconds) so that a step rate without its decimation is refused by type (ADR-PERF-02).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DeviceRate {
    world_steps_per_s: ExactRational,
    decimation: Decimation,
    h_s: Rational,
}

impl DeviceRate {
    /// Construct a typed `world-steps/s` device rate with mandatory `decimation` and `h_s`.
    pub fn world_steps_per_s(
        world_steps_per_s: ExactRational,
        decimation: Decimation,
        h_s: Rational,
    ) -> Result<Self, CoverageError> {
        if world_steps_per_s.num() == 0 {
            return Err(CoverageError::InvalidRate(
                "world-steps/s rate must be strictly positive".to_owned(),
            ));
        }
        Ok(Self {
            world_steps_per_s,
            decimation,
            h_s,
        })
    }

    /// Construct from an integer `world-steps/s` count with mandatory `decimation` and `h_s`.
    ///
    /// Also validates construction through [`frob_core::perf::units::Rate::steps`] (over a
    /// 1-second wall window) so all `N36-03` invariants hold by construction.
    pub fn from_world_steps_u64(
        world_steps_per_s: u64,
        decimation: Decimation,
        h_s: Rational,
    ) -> Result<Self, CoverageError> {
        if world_steps_per_s == 0 {
            return Err(CoverageError::InvalidRate(
                "world-steps/s rate must be strictly positive".to_owned(),
            ));
        }
        let settings = Settings::Matched {
            h: h_s,
            d: decimation,
            newton_iterations: 4,
        };
        let counts = StepCounts::from_total(world_steps_per_s, 0, 0)
            .map_err(|e| CoverageError::InvalidRate(e.to_string()))?;
        let rate = Rate::steps(
            StepUnit::WorldStepsPerSec,
            decimation,
            h_s,
            StepScope::PhysicsOnly,
            Inclusion::physics_only(),
            settings,
            counts,
            1.0,
        )
        .map_err(|e| CoverageError::InvalidRate(e.to_string()))?;
        Self::from_unit_rate(&rate)
    }

    /// Extract a typed [`DeviceRate`] from a [`frob_core::perf::units::Rate`].
    ///
    /// Refuses non-step-family rates or rates missing a decimation / physics step `h`,
    /// or non-integer wall windows that cannot be represented exactly over 1 s.
    pub fn from_unit_rate(rate: &Rate) -> Result<Self, CoverageError> {
        let decimation = rate.decimation().ok_or_else(|| {
            CoverageError::MissingUnitMetadata(format!(
                "rate with unit `{}` carries no decimation (ADR-PERF-02)",
                rate.unit().as_str()
            ))
        })?;
        let h_s = rate.h().ok_or_else(|| {
            CoverageError::MissingUnitMetadata(format!(
                "rate with unit `{}` carries no physics step h",
                rate.unit().as_str()
            ))
        })?;
        if !matches!(
            rate.unit(),
            RateUnit::WorldStepsPerSec | RateUnit::EnvStepsPerSec | RateUnit::WorldSecPerWallSec
        ) {
            return Err(CoverageError::MissingUnitMetadata(format!(
                "unit `{}` is not a step-family throughput rate",
                rate.unit().as_str()
            )));
        }
        let wall_s = rate.wall_s();
        if !(wall_s.is_finite() && wall_s > 0.0) {
            return Err(CoverageError::InvalidRate(
                "rate wall_s must be finite and positive".to_owned(),
            ));
        }
        // Convert wall_s to exact microsecond ratio (or exact integer seconds when whole).
        let (wall_num, wall_den) = if (wall_s - wall_s.round()).abs() == 0.0 && wall_s >= 1.0 {
            (wall_s as u128, 1u128)
        } else {
            let micros = (wall_s * 1_000_000.0).round();
            if micros <= 0.0 {
                return Err(CoverageError::InvalidRate(
                    "rate wall_s rounds to zero microseconds".to_owned(),
                ));
            }
            (micros as u128, 1_000_000u128)
        };
        let total_ws = rate
            .exact_world_steps()
            .map_err(|e| CoverageError::InvalidRate(e.to_string()))?;
        let inv_wall = ExactRational::new(wall_den, wall_num)
            .map_err(|e| CoverageError::Arithmetic(e.to_string()))?;
        let world_steps_per_s = total_ws
            .checked_mul_ratio(inv_wall.num(), inv_wall.den())
            .map_err(|e| CoverageError::Arithmetic(e.to_string()))?;
        Self::world_steps_per_s(world_steps_per_s, decimation, h_s)
    }

    #[must_use]
    pub const fn world_steps(self) -> ExactRational {
        self.world_steps_per_s
    }

    #[must_use]
    pub const fn decimation(self) -> Decimation {
        self.decimation
    }

    #[must_use]
    pub const fn h(self) -> Rational {
        self.h_s
    }

    /// Exact device simulated throughput `T · h` in world-seconds per wall second.
    pub fn world_seconds_per_second(self) -> Result<ExactRational, CoverageError> {
        self.world_steps_per_s
            .checked_mul_ratio(u128::from(self.h_s.num()), u128::from(self.h_s.den()))
            .map_err(|e| CoverageError::Arithmetic(e.to_string()))
    }
}

/// Exact referee coverage share: `share(c, ρ, T, h) = (c · ρ) / (T · h)`.
///
/// - `cores`: number of CPU cores running the referee (`>= 1`).
/// - `rho`: real-time factor per core (simulated seconds per wall second, `> 0`).
/// - `device_rate`: typed device rate carrying `T` (world-steps/s), mandatory `decimation`,
///   and step `h` (seconds).
pub fn share(
    cores: u64,
    rho: ExactRational,
    device_rate: DeviceRate,
) -> Result<ExactRational, CoverageError> {
    if cores == 0 {
        return Err(CoverageError::ZeroCores);
    }
    if rho.num() == 0 {
        return Err(CoverageError::InvalidRho(
            "rho must be strictly positive".to_owned(),
        ));
    }
    let referee_ws_per_s = rho
        .checked_mul_ratio(u128::from(cores), 1)
        .map_err(|e| CoverageError::Arithmetic(e.to_string()))?;
    let device_ws_per_s = device_rate.world_seconds_per_second()?;
    referee_ws_per_s
        .checked_mul_ratio(device_ws_per_s.den(), device_ws_per_s.num())
        .map_err(|e| CoverageError::Arithmetic(e.to_string()))
}

/// Exact `batch-cpu` shadow share `T_cpu / T_dev` when both rates use the same step `h`.
pub fn shadow_share_cpu(
    cpu_rate: DeviceRate,
    device_rate: DeviceRate,
) -> Result<ExactRational, CoverageError> {
    if cpu_rate.h() != device_rate.h() {
        return Err(CoverageError::MismatchedStepSize {
            cpu_h: cpu_rate.h(),
            device_h: device_rate.h(),
        });
    }
    cpu_rate
        .world_steps()
        .checked_mul_ratio(
            device_rate.world_steps().den(),
            device_rate.world_steps().num(),
        )
        .map_err(|e| CoverageError::Arithmetic(e.to_string()))
}

/// Coverage record pairing stated referee inputs with a claimed coverage share (`N36p1-02`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CoverageRecord {
    pub cores: u64,
    pub rho: ExactRational,
    pub rate: DeviceRate,
    pub claimed_share: ExactRational,
}

impl CoverageRecord {
    /// Parse a coverage record JSON object (`frob.perf.coverage.record/1`), including
    /// `crates/frob-conformance/fixtures/perf/full-referee-coverage-claim.json`.
    pub fn from_json_bytes(bytes: &[u8]) -> Result<Self, CoverageError> {
        let admitted = json::admit(bytes, &Limits::default())
            .map_err(|e| CoverageError::RecordParse(format!("JSON admission failed: {e}")))?;
        let root = admitted.value();
        if root.as_object().is_none() {
            return Err(CoverageError::RecordParse(
                "coverage record root must be a JSON object".to_owned(),
            ));
        }
        let cores_i64 = root
            .get("cores")
            .and_then(|v| v.as_int53().ok())
            .ok_or_else(|| {
                CoverageError::RecordParse("missing integer field `cores`".to_owned())
            })?;
        let cores = u64::try_from(cores_i64)
            .map_err(|_| CoverageError::RecordParse("`cores` must be non-negative".to_owned()))?;
        let rho_str = root
            .get("rho")
            .and_then(|v| v.as_str())
            .ok_or_else(|| CoverageError::RecordParse("missing string field `rho`".to_owned()))?;
        let rate_str = root
            .get("rate_world_steps_per_s")
            .and_then(|v| v.as_str())
            .ok_or_else(|| {
                CoverageError::RecordParse(
                    "missing string field `rate_world_steps_per_s`".to_owned(),
                )
            })?;
        let h_str = root
            .get("h_s")
            .and_then(|v| v.as_str())
            .ok_or_else(|| CoverageError::RecordParse("missing string field `h_s`".to_owned()))?;
        let dec_str = root
            .get("decimation")
            .and_then(|v| v.as_str())
            .ok_or_else(|| {
                CoverageError::RecordParse("missing string field `decimation`".to_owned())
            })?;
        let claim_str = root
            .get("claimed_share")
            .and_then(|v| v.as_str())
            .ok_or_else(|| {
                CoverageError::RecordParse("missing string field `claimed_share`".to_owned())
            })?;

        let rho = parse_exact_rational("rho", rho_str)?;
        let rate_val = parse_exact_rational("rate_world_steps_per_s", rate_str)?;
        let h = parse_positive_rational("h_s", h_str)?;
        let decimation = Decimation::parse(dec_str)
            .map_err(|e| CoverageError::RecordParse(format!("invalid `decimation`: {e}")))?;
        let claimed_share = parse_exact_rational("claimed_share", claim_str)?;
        let rate = DeviceRate::world_steps_per_s(rate_val, decimation, h)?;

        Ok(Self {
            cores,
            rho,
            rate,
            claimed_share,
        })
    }
}

/// Accepted verdict returned by [`check_claim`] when `claimed_share <= share(c, ρ, T, h)`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClaimVerdict {
    pub claimed_share: ExactRational,
    pub capacity_share: ExactRational,
    pub referee_world_seconds_per_s: ExactRational,
    pub device_world_seconds_per_s: ExactRational,
}

/// Finding returned by [`check_claim`] when `claimed_share > share(c, ρ, T, h)` (`CX-383`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CoverageClaimFinding {
    pub rule: &'static str,
    pub claimed_share: ExactRational,
    pub capacity_share: ExactRational,
    pub detail: String,
}

impl fmt::Display for CoverageClaimFinding {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "[{}] {}", self.rule, self.detail)
    }
}

impl std::error::Error for CoverageClaimFinding {}

/// Check a [`CoverageRecord`] against the exact referee capacity `share(c, ρ, T, h)`.
///
/// Any claimed share strictly above computed capacity returns `Err(CoverageClaimFinding)`
/// with `rule = "coverage-claim-exceeds-capacity"` naming both exact values and their
/// rounded decimals.
pub fn check_claim(
    record: &CoverageRecord,
) -> Result<Result<ClaimVerdict, CoverageClaimFinding>, CoverageError> {
    let capacity_share = share(record.cores, record.rho, record.rate)?;
    let referee_world_seconds_per_s = record
        .rho
        .checked_mul_ratio(u128::from(record.cores), 1)
        .map_err(|e| CoverageError::Arithmetic(e.to_string()))?;
    let device_world_seconds_per_s = record.rate.world_seconds_per_second()?;

    if record.claimed_share > capacity_share {
        let claimed_slash = format_slash(record.claimed_share);
        let cap_slash = format_slash(capacity_share);
        let claimed_dec = format_decimal(record.claimed_share, 5);
        let cap_dec = format_decimal(capacity_share, 5);
        return Ok(Err(CoverageClaimFinding {
            rule: FINDING_COVERAGE_CLAIM_EXCEEDS_CAPACITY,
            claimed_share: record.claimed_share,
            capacity_share,
            detail: format!(
                "claimed coverage share {claimed_slash} ({claimed_dec}) exceeds referee capacity \
                 {cap_slash} ({cap_dec}) for cores={}, rho={}, T={} world-steps/s, h={} s",
                record.cores,
                format_slash(record.rho),
                format_slash(record.rate.world_steps()),
                record.rate.h().to_slash_string(),
            ),
        }));
    }

    Ok(Ok(ClaimVerdict {
        claimed_share: record.claimed_share,
        capacity_share,
        referee_world_seconds_per_s,
        device_world_seconds_per_s,
    }))
}

/// One row of the `perf coverage` JSON output (`frob.perf.coverage/1`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CoverageEntry {
    pub cores: u64,
    pub rho: ExactRational,
    pub rate: DeviceRate,
    pub referee_world_seconds_per_s: ExactRational,
    pub device_world_seconds_per_s: ExactRational,
    pub share: ExactRational,
    pub claim_check: Option<Result<ExactRational, CoverageClaimFinding>>,
}

/// Complete JSON output payload for `cargo run -p frob-conformance --example perf -- coverage`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CoverageReport {
    pub entries: Vec<CoverageEntry>,
    pub batch_cpu_shadow: Option<CpuShadowEntry>,
}

/// Optional `batch-cpu` shadow evaluation inside [`CoverageReport`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CpuShadowEntry {
    pub cpu_rate: DeviceRate,
    pub device_rate: DeviceRate,
    pub cpu_world_seconds_per_s: ExactRational,
    pub device_world_seconds_per_s: ExactRational,
    pub shadow_share: ExactRational,
}

impl CoverageReport {
    /// True iff every optional claim check in the report passed.
    #[must_use]
    pub fn all_claims_accepted(&self) -> bool {
        self.entries
            .iter()
            .all(|e| !matches!(e.claim_check, Some(Err(_))))
    }

    /// Render canonical D0 JSON bytes (`frob.perf.coverage/1`).
    pub fn to_canonical_json(&self) -> Result<CanonicalBytes, CanonError> {
        canon::to_canonical(self)
    }
}

impl Canonical for CoverageReport {
    fn write(&self, w: CanonValue<'_>) -> Result<(), CanonError> {
        w.object(|o| {
            o.bool("all_claims_accepted", self.all_claims_accepted())?;
            if let Some(ref cpu) = self.batch_cpu_shadow {
                o.object("batch_cpu_shadow", |co| {
                    co.str(
                        "cpu_rate_world_steps_per_s",
                        &format_slash(cpu.cpu_rate.world_steps()),
                    )?;
                    co.str(
                        "cpu_world_seconds_per_s",
                        &format_slash(cpu.cpu_world_seconds_per_s),
                    )?;
                    co.str("decimation", &cpu.cpu_rate.decimation().to_slash_string())?;
                    co.str(
                        "device_rate_world_steps_per_s",
                        &format_slash(cpu.device_rate.world_steps()),
                    )?;
                    co.str(
                        "device_world_seconds_per_s",
                        &format_slash(cpu.device_world_seconds_per_s),
                    )?;
                    co.str("h_s", &cpu.cpu_rate.h().to_slash_string())?;
                    co.str("shadow_share_decimal", &format_decimal(cpu.shadow_share, 5))?;
                    co.str("shadow_share_exact", &format_slash(cpu.shadow_share))?;
                    co.str("shadow_share_pct", &format_percent(cpu.shadow_share, 2))?;
                    Ok(())
                })?;
            }
            o.array("entries", |arr| {
                for entry in &self.entries {
                    arr.push_object(|eo| {
                        if let Some(ref cc) = entry.claim_check {
                            eo.object("claim_check", |cco| match cc {
                                Ok(claimed) => {
                                    cco.str("capacity_share_exact", &format_slash(entry.share))?;
                                    cco.str("claimed_share_exact", &format_slash(*claimed))?;
                                    cco.str("status", "accepted")?;
                                    Ok(())
                                }
                                Err(finding) => {
                                    cco.str(
                                        "capacity_share_decimal",
                                        &format_decimal(finding.capacity_share, 5),
                                    )?;
                                    cco.str(
                                        "capacity_share_exact",
                                        &format_slash(finding.capacity_share),
                                    )?;
                                    cco.str(
                                        "claimed_share_decimal",
                                        &format_decimal(finding.claimed_share, 5),
                                    )?;
                                    cco.str(
                                        "claimed_share_exact",
                                        &format_slash(finding.claimed_share),
                                    )?;
                                    cco.str("detail", &finding.detail)?;
                                    cco.str("finding", finding.rule)?;
                                    cco.str("status", "rejected")?;
                                    Ok(())
                                }
                            })?;
                        }
                        eo.int53("cores", i64::try_from(entry.cores).unwrap_or(i64::MAX))?;
                        eo.str("decimation", &entry.rate.decimation().to_slash_string())?;
                        eo.str(
                            "device_world_seconds_per_s",
                            &format_slash(entry.device_world_seconds_per_s),
                        )?;
                        eo.str(
                            "device_world_seconds_per_s_decimal",
                            &format_decimal(entry.device_world_seconds_per_s, 3),
                        )?;
                        eo.str("h_s", &entry.rate.h().to_slash_string())?;
                        eo.str(
                            "rate_world_steps_per_s",
                            &format_slash(entry.rate.world_steps()),
                        )?;
                        eo.str(
                            "referee_world_seconds_per_s",
                            &format_slash(entry.referee_world_seconds_per_s),
                        )?;
                        eo.str(
                            "referee_world_seconds_per_s_decimal",
                            &format_decimal(entry.referee_world_seconds_per_s, 3),
                        )?;
                        eo.str("rho", &format_slash(entry.rho))?;
                        eo.str("rho_decimal", &format_decimal(entry.rho, 3))?;
                        eo.str("share_decimal", &format_decimal(entry.share, 5))?;
                        eo.str("share_exact", &format_slash(entry.share))?;
                        eo.str("share_pct", &format_percent(entry.share, 3))?;
                        Ok(())
                    })?;
                }
                Ok(())
            })?;
            o.str("evidence_class", "Exact")?;
            o.str("schema", "frob.perf.coverage/1")?;
            Ok(())
        })
    }
}

/// Parse an exact non-negative rational string:
/// - integer (`"1700000"`, `"24"`),
/// - decimal (`"0.002"`, `"0.2"`, `"1.0"`),
/// - scientific notation (`"1.7e6"`, `"2.0e6"`, `"5e5"`, `"2e-3"`),
/// - slash rational (`"1/500"`, `"3/425"`).
///
/// Pure integer arithmetic; zero `f64` parsing.
pub fn parse_exact_rational(field: &str, raw: &str) -> Result<ExactRational, CoverageError> {
    let s = raw.trim();
    if s.is_empty() {
        return Err(CoverageError::ParseNumber {
            field: field.to_owned(),
            reason: "empty string".to_owned(),
        });
    }
    if s.starts_with('-') {
        return Err(CoverageError::ParseNumber {
            field: field.to_owned(),
            reason: format!("negative value `{s}` not permitted"),
        });
    }
    if let Some((a, b)) = s.split_once('/') {
        if b.contains('/') {
            return Err(CoverageError::ParseNumber {
                field: field.to_owned(),
                reason: format!("multiple `/` in `{s}`"),
            });
        }
        let num = parse_u128_digits(field, a.trim())?;
        let den = parse_u128_digits(field, b.trim())?;
        return ExactRational::new(num, den).map_err(|e| CoverageError::ParseNumber {
            field: field.to_owned(),
            reason: e.to_string(),
        });
    }

    // Split optional scientific exponent `e`/`E`.
    let (mantissa, exp10): (&str, i32) = if let Some(pos) = s.find(['e', 'E']) {
        let m = &s[..pos];
        let e_str = &s[pos + 1..];
        let exp: i32 = e_str.parse().map_err(|_| CoverageError::ParseNumber {
            field: field.to_owned(),
            reason: format!("invalid exponent `{e_str}` in `{s}`"),
        })?;
        if !(-18..=18).contains(&exp) {
            return Err(CoverageError::ParseNumber {
                field: field.to_owned(),
                reason: format!("exponent `{exp}` out of exact range -18..=18"),
            });
        }
        (m, exp)
    } else {
        (s, 0)
    };

    let (digits_num, frac_places): (u128, i32) =
        if let Some((whole, frac)) = mantissa.split_once('.') {
            if whole.is_empty() || frac.is_empty() {
                return Err(CoverageError::ParseNumber {
                    field: field.to_owned(),
                    reason: format!("malformed decimal `{s}`"),
                });
            }
            let clean_whole: String = whole.chars().filter(|&c| c != '_').collect();
            let clean_frac: String = frac.chars().filter(|&c| c != '_').collect();
            if !clean_whole.bytes().all(|b| b.is_ascii_digit())
                || !clean_frac.bytes().all(|b| b.is_ascii_digit())
            {
                return Err(CoverageError::ParseNumber {
                    field: field.to_owned(),
                    reason: format!("non-digit in decimal `{s}`"),
                });
            }
            let combined = format!("{clean_whole}{clean_frac}");
            let n = parse_u128_digits(field, &combined)?;
            let fp = i32::try_from(clean_frac.len()).map_err(|_| CoverageError::ParseNumber {
                field: field.to_owned(),
                reason: "too many fractional digits".to_owned(),
            })?;
            (n, fp)
        } else {
            let clean: String = mantissa.chars().filter(|&c| c != '_').collect();
            (parse_u128_digits(field, &clean)?, 0)
        };

    let net_exp = exp10 - frac_places;
    if net_exp >= 0 {
        let factor = pow10_u128(field, net_exp as u32)?;
        let num = digits_num
            .checked_mul(factor)
            .ok_or_else(|| CoverageError::ParseNumber {
                field: field.to_owned(),
                reason: format!("overflow scaling `{s}`"),
            })?;
        ExactRational::new(num, 1).map_err(|e| CoverageError::Arithmetic(e.to_string()))
    } else {
        let den = pow10_u128(field, (-net_exp) as u32)?;
        ExactRational::new(digits_num, den).map_err(|e| CoverageError::Arithmetic(e.to_string()))
    }
}

/// Parse a strictly positive reduced [`frob_core::perf::units::Rational`] from any exact
/// decimal, scientific, or slash string.
pub fn parse_positive_rational(field: &str, raw: &str) -> Result<Rational, CoverageError> {
    let exact = parse_exact_rational(field, raw)?;
    if exact.num() == 0 {
        return Err(CoverageError::ParseNumber {
            field: field.to_owned(),
            reason: "must be strictly positive".to_owned(),
        });
    }
    let num = u64::try_from(exact.num()).map_err(|_| CoverageError::ParseNumber {
        field: field.to_owned(),
        reason: "numerator exceeds u64".to_owned(),
    })?;
    let den = u64::try_from(exact.den()).map_err(|_| CoverageError::ParseNumber {
        field: field.to_owned(),
        reason: "denominator exceeds u64".to_owned(),
    })?;
    Rational::new(num, den).map_err(|e| CoverageError::ParseNumber {
        field: field.to_owned(),
        reason: e.to_string(),
    })
}

fn parse_u128_digits(field: &str, s: &str) -> Result<u128, CoverageError> {
    if s.is_empty() || !s.bytes().all(|b| b.is_ascii_digit()) {
        return Err(CoverageError::ParseNumber {
            field: field.to_owned(),
            reason: format!("expected unsigned integer digits, got `{s}`"),
        });
    }
    s.parse::<u128>().map_err(|_| CoverageError::ParseNumber {
        field: field.to_owned(),
        reason: format!("integer overflow in `{s}`"),
    })
}

fn pow10_u128(field: &str, exp: u32) -> Result<u128, CoverageError> {
    10u128
        .checked_pow(exp)
        .ok_or_else(|| CoverageError::ParseNumber {
            field: field.to_owned(),
            reason: format!("10^{exp} overflows u128"),
        })
}

/// Format an [`ExactRational`] canonically as `"p"` (if integer) or `"p/q"`.
#[must_use]
pub fn format_slash(r: ExactRational) -> String {
    if r.den() == 1 {
        r.num().to_string()
    } else {
        format!("{}/{}", r.num(), r.den())
    }
}

/// Format an [`ExactRational`] rounded half-up to `places` decimal digits using pure integer
/// arithmetic (D0 deterministic; zero floating-point rounding).
#[must_use]
pub fn format_decimal(r: ExactRational, places: u32) -> String {
    let scale = 10u128.pow(places);
    // Compute floor(r * scale + 1/2) = (2 * num * scale + den) / (2 * den) using wide logic.
    let n = r.num();
    let d = r.den();
    let scaled_q = (n / d) * scale;
    let rem = n % d;
    let rem_scaled = rem.saturating_mul(scale);
    let frac_q = rem_scaled / d;
    let frac_r = rem_scaled % d;
    let carry = u128::from(frac_r.saturating_mul(2) >= d);
    let total = scaled_q + frac_q + carry;
    if places == 0 {
        return total.to_string();
    }
    let whole = total / scale;
    let frac = total % scale;
    format!("{whole}.{frac:0width$}", width = places as usize)
}

/// Format an [`ExactRational`] share as a percentage (`r * 100`) rounded half-up to `places`
/// decimal digits (e.g. `0.141%`).
#[must_use]
pub fn format_percent(r: ExactRational, places: u32) -> String {
    let pct = r.checked_mul_ratio(100, 1).unwrap_or(r);
    format!("{}%", format_decimal(pct, places))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn h_2ms() -> Rational {
        Rational::new(1, 500).expect("2 ms = 1/500 s")
    }

    fn dec_10() -> Decimation {
        Decimation::integer(10).expect("d = 10")
    }

    fn dev_rate(world_steps_per_s: u64) -> DeviceRate {
        DeviceRate::from_world_steps_u64(world_steps_per_s, dec_10(), h_2ms())
            .expect("valid device rate")
    }

    /// KA-821: humanoid at 1.7 M world-steps/s, h = 2 ms -> 3,400 world-s/s;
    /// 24 cores at rho = 0.2..1.0 cover 4.8..24 world-s/s -> 0.00141..0.00706 (0.14%..0.71%).
    #[test]
    fn coverage_humanoid() {
        let h_rate = dev_rate(1_700_000);
        assert_eq!(
            h_rate.world_seconds_per_second().expect("T*h"),
            ExactRational::from_u64(3_400)
        );
        let rho_lo = parse_exact_rational("rho", "0.2").expect("0.2");
        let rho_hi = parse_exact_rational("rho", "1.0").expect("1.0");
        let s_lo = share(24, rho_lo, h_rate).expect("share lo");
        let s_hi = share(24, rho_hi, h_rate).expect("share hi");
        assert_eq!(s_lo, ExactRational::new(3, 2_125).expect("3/2125"));
        assert_eq!(s_hi, ExactRational::new(3, 425).expect("3/425"));
        assert_eq!(format_decimal(s_lo, 5), "0.00141");
        assert_eq!(format_decimal(s_hi, 5), "0.00706");

        // Negative control from N36p1-02: dividing by T instead of T*h gives a share 500x
        // too small at h = 2 ms and fails the KA-821 humanoid figure.
        let cores_over_t = ExactRational::new(24, 1_700_000).expect("24 / 1.7M reduced");
        let buggy_div_by_t = rho_lo
            .checked_mul_ratio(cores_over_t.num(), cores_over_t.den())
            .expect("buggy formula");
        assert_ne!(
            buggy_div_by_t, s_lo,
            "dividing by T instead of T*h must disagree with KA-821"
        );
        assert_eq!(
            buggy_div_by_t.checked_mul_ratio(500, 1).expect("500x"),
            s_lo,
            "omitting h = 2ms makes share exactly 500x too small"
        );
    }

    /// KA-821: quadruped floor at 2.0 M world-steps/s, h = 2 ms -> 4,000 world-s/s;
    /// 24 cores at rho = 0.2 -> 0.0012 exact; at rho = 1.0 -> 0.006 exact.
    #[test]
    fn coverage_quadruped_floor() {
        let q_rate = dev_rate(2_000_000);
        assert_eq!(
            q_rate.world_seconds_per_second().expect("T*h"),
            ExactRational::from_u64(4_000)
        );
        let s_lo =
            share(24, parse_exact_rational("rho", "0.2").expect("0.2"), q_rate).expect("share lo");
        let s_hi =
            share(24, parse_exact_rational("rho", "1.0").expect("1.0"), q_rate).expect("share hi");
        assert_eq!(s_lo, ExactRational::new(3, 2_500).expect("0.0012"));
        assert_eq!(s_hi, ExactRational::new(3, 500).expect("0.006"));
        assert_eq!(format_decimal(s_lo, 4), "0.0012");
        assert_eq!(format_decimal(s_hi, 3), "0.006");
    }

    /// Q at 4.0 M ambition -> 0.0006 to 0.003 (half of floor);
    /// H at 2.55 M ambition -> 0.00094 to 0.0047 (two thirds of tolerance).
    #[test]
    fn coverage_at_ambitions() {
        let rho_lo = parse_exact_rational("rho", "0.2").expect("0.2");
        let rho_hi = parse_exact_rational("rho", "1.0").expect("1.0");

        let q_amb = dev_rate(4_000_000);
        let q_lo = share(24, rho_lo, q_amb).expect("q amb lo");
        let q_hi = share(24, rho_hi, q_amb).expect("q amb hi");
        assert_eq!(q_lo, ExactRational::new(3, 5_000).expect("0.0006"));
        assert_eq!(q_hi, ExactRational::new(3, 1_000).expect("0.003"));
        assert_eq!(format_decimal(q_lo, 4), "0.0006");
        assert_eq!(format_decimal(q_hi, 3), "0.003");

        let h_amb = dev_rate(2_550_000);
        let h_lo = share(24, rho_lo, h_amb).expect("h amb lo");
        let h_hi = share(24, rho_hi, h_amb).expect("h amb hi");
        assert_eq!(h_lo, ExactRational::new(2, 2_125).expect("2/2125"));
        assert_eq!(h_hi, ExactRational::new(2, 425).expect("2/425"));
        assert_eq!(format_decimal(h_lo, 5), "0.00094");
        assert_eq!(format_decimal(h_hi, 4), "0.0047");
    }

    /// Upper end: device at 500,000 world-steps/s (1,000 world-s/s at h = 2 ms) -> 0.024 exact.
    #[test]
    fn coverage_upper_end() {
        let rate = dev_rate(500_000);
        assert_eq!(
            rate.world_seconds_per_second().expect("T*h"),
            ExactRational::from_u64(1_000)
        );
        let s = share(24, ExactRational::from_u64(1), rate).expect("share");
        assert_eq!(s, ExactRational::new(3, 125).expect("0.024"));
        assert_eq!(format_decimal(s, 3), "0.024");
    }

    /// All 36 cores ambition on Mac: share(36, 1.0, 1.7M, 0.002) = 9/850 ≈ 0.0106 (> 1%).
    #[test]
    fn all_cores_ambition() {
        let s = share(36, ExactRational::from_u64(1), dev_rate(1_700_000)).expect("share");
        assert_eq!(s, ExactRational::new(9, 850).expect("9/850"));
        assert_eq!(format_decimal(s, 4), "0.0106");
        assert!(s > ExactRational::new(1, 100).expect("1%"));
    }

    /// KA-821: batch-cpu at 275 k world-steps/s = 550 world-s/s -> 275,000 / 1,700,000 = 11/68 ≈ 0.162.
    #[test]
    fn batch_cpu_shadow() {
        let cpu = dev_rate(275_000);
        let dev = dev_rate(1_700_000);
        assert_eq!(
            cpu.world_seconds_per_second().expect("cpu ws/s"),
            ExactRational::from_u64(550)
        );
        let s = shadow_share_cpu(cpu, dev).expect("shadow share");
        assert_eq!(s, ExactRational::new(11, 68).expect("11/68"));
        assert_eq!(format_decimal(s, 3), "0.162");
    }

    /// CX-383: with 24 cores, rho <= 1, h = 2 ms, share == 1 at T = 12,000 and share < 1 for
    /// every T > 12,000; planted `full-referee-coverage-claim` (claimed 1.0 at 1.7M) is
    /// rejected with `coverage-claim-exceeds-capacity`, while claimed 0.007 is accepted.
    #[test]
    fn referee_cannot_cover_everything() {
        let one = ExactRational::from_u64(1);
        let at_boundary = share(24, one, dev_rate(12_000)).expect("at 12,000");
        assert_eq!(at_boundary, one);
        for t in [12_001u64, 50_000, 500_000, 1_700_000, 2_000_000, 4_000_000] {
            let s = share(24, one, dev_rate(t)).expect("share");
            assert!(
                s < one,
                "expected share < 1 for T={t} > 12,000, got {}",
                format_slash(s)
            );
        }

        let planted = CoverageRecord {
            cores: 24,
            rho: one,
            rate: dev_rate(1_700_000),
            claimed_share: one,
        };
        let finding = check_claim(&planted)
            .expect("valid inputs")
            .expect_err("full coverage claim at 1.7M must be rejected");
        assert_eq!(finding.rule, FINDING_COVERAGE_CLAIM_EXCEEDS_CAPACITY);
        assert_eq!(finding.claimed_share, one);
        assert_eq!(
            finding.capacity_share,
            ExactRational::new(3, 425).expect("3/425")
        );
        assert!(finding.detail.contains("3/425"));
        assert!(finding.detail.contains("0.00706"));

        let valid = CoverageRecord {
            claimed_share: parse_exact_rational("claimed_share", "0.007").expect("0.007"),
            ..planted
        };
        let verdict = check_claim(&valid)
            .expect("valid inputs")
            .expect("0.007 <= 0.0070588 must be accepted");
        assert_eq!(
            verdict.capacity_share,
            ExactRational::new(3, 425).expect("3/425")
        );
    }
}
