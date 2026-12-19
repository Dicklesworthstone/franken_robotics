//! N36-20 admission and settlement. All decisions use integer microseconds,
//! never rounded device hours or point estimates. The ledger owner holds
//! its writer lock from the consumption snapshot through reservation.

use crate::envelope_escrow::{
    ComputeEnvelopePolicy, EnvelopeClass, EnvelopeLimits, RequestApprovalRow,
};
use crate::refusal::{Refusal, RefusalCode, Repair, RetryPolicy};
use crate::registries::{ComputeRegistries, RootKind, scratch_hold};
use crate::registry::refusals::RefusalRegistry;
use std::collections::BTreeSet;
use std::sync::OnceLock;

pub const US_PER_SECOND: u64 = 1_000_000;
pub const US_PER_HOUR: u64 = 3600 * US_PER_SECOND;
pub const GIB: u64 = 1 << 30;
const GRACE_US: u64 = 600 * US_PER_SECOND;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Demand {
    pub scope: String,
    pub machine: String,
    pub memory_bytes: u64,
    pub cores: u32,
    pub devices: Vec<u32>,
    pub wall_s_upper: u64,
}

impl Demand {
    #[must_use]
    pub fn device_s_upper(&self) -> u64 {
        self.wall_s_upper.saturating_mul(self.devices.len() as u64)
    }

    #[must_use]
    pub fn device_us_upper(&self) -> u64 {
        self.device_s_upper().saturating_mul(US_PER_SECOND)
    }

    #[must_use]
    pub fn valid(&self) -> bool {
        (self.scope == "adhoc" || valid_citation(&self.scope))
            && !self.machine.trim().is_empty()
            && self.memory_bytes > 0
            && self.cores > 0
            && self.wall_s_upper > 0
            && !self.devices.is_empty()
            && self.devices.iter().collect::<BTreeSet<_>>().len() == self.devices.len()
    }

    #[must_use]
    pub fn summary(&self) -> String {
        format!(
            "scope={} machine={} memory_bytes={} cores={} devices={:?} wall_s_upper={} device_s_upper={}",
            self.scope,
            self.machine,
            self.memory_bytes,
            self.cores,
            self.devices,
            self.wall_s_upper,
            self.device_s_upper()
        )
    }

    fn exceeds(&self, limits: EnvelopeLimits) -> Option<&'static str> {
        if self.memory_bytes > limits.mem_gib.saturating_mul(GIB) {
            Some("memory")
        } else if self.cores > limits.cores {
            Some("cores")
        } else if self.devices.len() > limits.devices as usize {
            Some("devices")
        } else if self.wall_s_upper > limits.wall_s_per_run {
            Some("wall")
        } else {
            None
        }
    }
}

#[must_use]
pub fn valid_citation(scope: &str) -> bool {
    scope.split_once(':').is_some_and(|(kind, name)| {
        matches!(kind, "gate" | "campaign" | "pretrain")
            && !name.is_empty()
            && name
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || b"_.-".contains(&c))
    })
}

/// RFC3339 UTC via the proleptic Gregorian civil-from-days algorithm.
#[must_use]
pub fn utc(us: u64) -> String {
    let seconds = us / US_PER_SECOND;
    let z = seconds / 86400 + 719_468;
    let era = z / 146_097;
    let doe = z % 146_097;
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + u64::from(m <= 2);
    format!(
        "{y:04}-{m:02}-{d:02}T{:02}:{:02}:{:02}.{:06}Z",
        seconds / 3600 % 24,
        seconds / 60 % 60,
        seconds % 60,
        us % US_PER_SECOND
    )
}

fn valid_date(s: &str) -> bool {
    let b = s.as_bytes();
    if b.len() != 10
        || b[4] != b'-'
        || b[7] != b'-'
        || !s.is_ascii()
        || b.iter().filter(|n| n.is_ascii_digit()).count() != 8
    {
        return false;
    }
    let y = s[..4].parse::<u32>().unwrap_or(0);
    let leap = y.is_multiple_of(4) && (!y.is_multiple_of(100) || y.is_multiple_of(400));
    let days = match &s[5..7] {
        "01" | "03" | "05" | "07" | "08" | "10" | "12" => 31,
        "04" | "06" | "09" | "11" => 30,
        "02" => 28 + u32::from(leap),
        _ => return false,
    };
    (1..=days).contains(&s[8..].parse().unwrap_or(0))
}

#[derive(Clone, Copy, Debug)]
pub struct InForce<'a> {
    pub class: EnvelopeClass,
    pub limits: EnvelopeLimits,
    pub row: Option<&'a RequestApprovalRow>,
}

impl InForce<'_> {
    #[must_use]
    pub fn remaining_us(self, consumed_us: u64) -> Option<u64> {
        (self.class != EnvelopeClass::E0).then(|| {
            self.limits
                .device_hours_milli
                .saturating_mul(US_PER_HOUR / 1000)
                .saturating_sub(consumed_us)
        })
    }
}

fn scope_class(scope: &str) -> Option<EnvelopeClass> {
    match scope.split_once(':')?.0 {
        "gate" => Some(EnvelopeClass::E1),
        "campaign" => Some(EnvelopeClass::E2),
        "pretrain" => Some(EnvelopeClass::E3),
        _ => None,
    }
}

fn has_kill_rule(row: &RequestApprovalRow) -> bool {
    !row.ceiling.trim().is_empty() && !row.kill_rule.trim().is_empty()
}

/// Invalid dates, unratified classes, ambiguous rows, and missing policy
/// never enlarge E0. The only scoped amendment grants no larger per-run
/// vector than E0 and requires the named, metered launcher.
#[must_use]
pub fn class_in_force<'a>(
    scope: &str,
    registry: &'a ComputeEnvelopePolicy,
    today: &str,
) -> InForce<'a> {
    let baseline = InForce {
        class: EnvelopeClass::E0,
        limits: EnvelopeLimits::e0_default(),
        row: None,
    };
    if !valid_date(today) || !valid_citation(scope) {
        return baseline;
    }
    let mut rows = registry.requests.iter().filter(|r| {
        let pilot = r.metered_pilot.is_some()
            && r.class == EnvelopeClass::E1
            && r.limits.fits_within(&EnvelopeLimits {
                device_hours_milli: u64::MAX,
                ..EnvelopeLimits::e0_default()
            });
        (r.approved || pilot)
            && valid_date(&r.date)
            && r.date.as_str() <= today
            && (r.expires.is_empty() || (valid_date(&r.expires) && r.expires.as_str() >= today))
            && r.admits.iter().any(|s| s == scope)
            && registry
                .classes
                .get(&r.class)
                .is_some_and(|c| r.limits.fits_within(&c.limits))
            && (scope_class(scope) == Some(r.class)
                || (r.class == EnvelopeClass::E2 && scope.starts_with("gate:")))
            && (r.class != EnvelopeClass::E3 || has_kill_rule(r))
    });
    match (rows.next(), rows.next()) {
        (Some(r), None) => InForce {
            class: r.class,
            limits: r.limits,
            row: Some(r),
        },
        _ => baseline,
    }
}

/// The estimate is independent of approval. An adhoc estimate may recommend
/// E1 for a later request, but this never admits an unnamed E1 job.
#[must_use]
pub fn needed_class(
    d: &Demand,
    consumed_us: u64,
    registry: &ComputeEnvelopePolicy,
) -> Option<EnvelopeClass> {
    if !d.valid() {
        return None;
    }
    if d.exceeds(EnvelopeLimits::e0_default()).is_none() {
        return Some(EnvelopeClass::E0);
    }
    let class = if d.scope == "adhoc" {
        EnvelopeClass::E1
    } else {
        scope_class(&d.scope)?
    };
    let limits = registry.classes.get(&class)?.limits;
    if d.exceeds(limits).is_some()
        || consumed_us.saturating_add(d.device_us_upper())
            > limits.device_hours_milli.saturating_mul(US_PER_HOUR / 1000)
            && d.scope != "adhoc"
    {
        return None;
    }
    if class == EnvelopeClass::E3
        && !registry
            .requests
            .iter()
            .any(|r| r.class == class && has_kill_rule(r) && r.admits.contains(&d.scope))
    {
        return None;
    }
    Some(class)
}

#[must_use]
pub fn not_run_reason(class: EnvelopeClass) -> String {
    format!("OPEN-SPARK-2: class {class} not approved")
}

#[must_use]
pub fn device_hours(steps: u64, steps_per_second: u64) -> f64 {
    steps as f64 / (steps_per_second as f64 * 3600.0)
}

#[must_use]
pub fn elapsed_days(hours: f64, devices: u32) -> f64 {
    hours / (24.0 * f64::from(devices))
}

/// Ranked actions come from the refusal registry. Dynamic text belongs in
/// detail so callers can compare the actions to the registered row exactly.
#[must_use]
pub fn refused(
    d: &Demand,
    pointer: &str,
    required: String,
    class: Option<EnvelopeClass>,
    row: Option<&RequestApprovalRow>,
    max_wall: u64,
) -> Box<Refusal> {
    static REPAIRS: OnceLock<Vec<String>> = OnceLock::new();
    let actions = REPAIRS.get_or_init(|| {
        RefusalRegistry::load()
            .ok()
            .and_then(|r| {
                r.row(RefusalCode::FrobRef761)
                    .map(|row| row.repairs.clone())
            })
            .unwrap_or_default()
    });
    let needed = class.map_or_else(|| "above every class".to_owned(), |c| c.to_string());
    let repairs = actions
        .iter()
        .enumerate()
        .map(|(i, action)| match i {
            0 => Repair::with_detail(action, format!("{required}, maximum duration {max_wall} s")),
            2 => Repair::with_detail(
                action,
                format!(
                    "request {needed} {} --envelope-scope {}",
                    row.map_or("", |r| r.id.as_str()),
                    d.scope
                ),
            ),
            3 if row.is_some() => {
                Repair::with_detail(action, row.map_or("", |r| r.not_approved_fallback.as_str()))
            }
            _ => Repair::new(action),
        })
        .collect();
    Box::new(Refusal::new(
        RefusalCode::FrobRef761,
        "job exceeds the compute envelope in force",
        pointer,
        format!("{} needed={needed}", d.summary()),
        required,
        "",
        RetryPolicy::AfterChange,
        repairs,
    ))
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Permit {
    pub id: String,
    pub job: String,
    pub demand: Demand,
    pub started_us: u64,
    pub class: EnvelopeClass,
    pub class_of_record: EnvelopeClass,
    pub needed: EnvelopeClass,
    pub request: Option<String>,
    pub metered_pilot: Option<String>,
    pub root: RootKind,
    pub digest: String,
    pub class_wall_s: u64,
}

impl Permit {
    #[must_use]
    pub fn declared_left_us(&self, now_us: u64) -> u64 {
        self.started_us
            .saturating_add(self.demand.wall_s_upper.saturating_mul(US_PER_SECOND))
            .saturating_sub(now_us)
    }

    /// A stale declaration is never adopted. An abandoned launcher is
    /// charged once, after the class wall limit and ten-minute grace.
    #[must_use]
    pub fn abandoned(&self, now_us: u64) -> Option<Settlement> {
        let wall_us = self.class_wall_s.saturating_mul(US_PER_SECOND);
        (now_us.saturating_sub(self.started_us) >= wall_us.saturating_add(GRACE_US)).then(|| {
            Settlement {
                permit: self.clone(),
                usage: Usage {
                    wall_us,
                    core_us: 0,
                    peak_memory_bytes: 0,
                    outcome: Outcome::Unsettled,
                },
            }
        })
    }

    pub fn contains(&self, d: &Demand, now_us: u64) -> Result<(), Box<Refusal>> {
        let left = self.declared_left_us(now_us);
        let pointer = if d.memory_bytes > self.demand.memory_bytes {
            "memory"
        } else if d.cores > self.demand.cores {
            "cores"
        } else if !d.devices.iter().all(|id| self.demand.devices.contains(id)) {
            "devices"
        } else if d.wall_s_upper.saturating_mul(US_PER_SECOND) > left {
            "wall"
        } else {
            return Ok(());
        };
        Err(refused(
            d,
            pointer,
            format!("{} remaining_us={left}", self.demand.summary()),
            Some(self.class),
            None,
            left / US_PER_SECOND,
        ))
    }
}

/// Linear ownership of a live reservation. There is no public constructor,
/// clone, or deserialization route. A stored Permit is not launch authority.
#[derive(Debug)]
#[must_use = "every admitted launch needs a settlement"]
pub struct Admitted(Permit);

impl Admitted {
    #[must_use]
    pub fn permit(&self) -> &Permit {
        &self.0
    }
}

pub struct Admission<'a> {
    pub registries: &'a ComputeRegistries,
    pub consumed_us: u64,
    pub started_us: u64,
    pub id: String,
    pub job: String,
    pub request: Option<&'a str>,
}

pub fn admit(d: Demand, a: Admission<'_>) -> Result<Admitted, Box<Refusal>> {
    let date = utc(a.started_us);
    let today = date.split_once('T').map_or("", |(date, _)| date);
    let policy = a.registries.decision();
    let active = class_in_force(&d.scope, policy, today);
    let record = class_in_force(&d.scope, a.registries.record(), today);
    let needed = needed_class(&d, a.consumed_us, policy);
    let approved = active.row;
    let matching =
        approved.or_else(|| policy.requests.iter().find(|r| r.admits.contains(&d.scope)));
    let limits = active.limits;
    let remaining = active.remaining_us(a.consumed_us);
    let max_wall = remaining.map_or(limits.wall_s_per_run, |left| {
        limits
            .wall_s_per_run
            .min(left / US_PER_SECOND / (d.devices.len() as u64).max(1))
    });
    let refuse = |pointer| {
        let mut required = format!(
            "{} memory={} GiB cores={} devices={} wall={} s",
            active.class, limits.mem_gib, limits.cores, limits.devices, limits.wall_s_per_run
        );
        if let Some(left) = remaining {
            required += &format!(
                " remaining_device_hours={}",
                left as f64 / US_PER_HOUR as f64
            );
        }
        refused(&d, pointer, required, needed, matching, max_wall)
    };
    if !d.valid() || a.id.is_empty() || a.job.is_empty() || a.started_us == 0 {
        return Err(refuse("demand"));
    }
    if a.request.is_some() && a.request != approved.map(|r| r.id.as_str()) {
        return Err(refuse("request"));
    }
    if let Some(pointer) = d.exceeds(limits) {
        return Err(refuse(pointer));
    }
    if remaining.is_some_and(|left| d.device_us_upper() > left) {
        return Err(refuse("device_hours"));
    }
    if d.scope.starts_with("pretrain:") && matching.is_some_and(|row| !has_kill_rule(row)) {
        return Err(refuse("ceiling"));
    }
    let Some(needed) = needed else {
        return Err(refuse("scope"));
    };
    let root = a.registries.kind();
    let pilot = record.row.and_then(|r| r.metered_pilot.as_ref());
    if pilot.is_some() && (root != RootKind::Embedded || a.request.is_none()) {
        return Err(refuse("request"));
    }
    // The same class can carry tighter limits in the record than in scratch.
    if scratch_hold(needed, record.class, root).is_some()
        || (root == RootKind::Override
            && (d.exceeds(record.limits).is_some()
                || record
                    .remaining_us(a.consumed_us)
                    .is_some_and(|left| d.device_us_upper() > left)))
    {
        let mut r = refuse("scope");
        r.detail = Some("scratch-approval".to_owned());
        r.required = format!("{} of record, scratch_verdict: admitted", record.class);
        return Err(r);
    }
    Ok(Admitted(Permit {
        id: a.id,
        job: a.job,
        started_us: a.started_us,
        demand: d,
        class: active.class,
        class_of_record: record.class,
        needed,
        request: approved.map(|r| r.id.clone()),
        metered_pilot: pilot.cloned(),
        root,
        digest: a.registries.digest().to_hex(),
        class_wall_s: limits.wall_s_per_run.min(record.limits.wall_s_per_run),
    }))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Outcome {
    Completed,
    Failed,
    TimedOut,
    LimitBreach,
    Cancelled,
    Unsettled,
}

impl Outcome {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Completed => "completed",
            Self::Failed => "failed",
            Self::TimedOut => "timed-out",
            Self::LimitBreach => "limit-breach",
            Self::Cancelled => "cancelled",
            Self::Unsettled => "unsettled",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Usage {
    pub wall_us: u64,
    pub core_us: u64,
    pub peak_memory_bytes: u64,
    pub outcome: Outcome,
}

#[derive(Debug, PartialEq, Eq)]
pub struct Settlement {
    pub permit: Permit,
    pub usage: Usage,
}

impl Settlement {
    #[must_use]
    pub fn device_us(&self) -> u64 {
        self.usage
            .wall_us
            .saturating_mul(self.permit.demand.devices.len() as u64)
    }
}

#[must_use]
pub fn settle(token: Admitted, usage: Usage) -> Settlement {
    Settlement {
        permit: token.0,
        usage,
    }
}
