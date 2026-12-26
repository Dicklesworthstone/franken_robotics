//! Narrow bridge to in-process Dispatch. Runs and requested landing
//! simulations are metered. Static reads and schema errors remain free.
use super::*;
use crate::dispatch::{
    AdmissionControl, DispatchCx, DispatchError, ResolvedRequest, SessionBudget, TerminalDecision,
};
use crate::envelope::{Cost, Envelope, JsonBody, Warning};
#[cfg(feature = "referee")]
use crate::envelope::{HandlerFault, RefusalFields};
use frob_core::envelope::{GIB, Outcome};
use frob_core::refusal::{RefusalCode, Repair, RetryPolicy};
use std::sync::{Arc, Mutex};

pub(crate) struct LocalRun {
    pub admission: AdmittedRun,
    pub control: Arc<AdmissionControl>,
    meter: Meter,
    initial: ProcessUsage,
}

pub(crate) fn wall_budget_refusal() -> Refusal {
    Refusal::new(
        RefusalCode::FrobRef702,
        "run stopped at its wall limit",
        "/budget/wall_seconds",
        "deadline",
        "within admitted wall limit",
        "s",
        RetryPolicy::AfterChange,
        vec![Repair::new("Reduce the duration and submit with a new key")],
    )
}

#[cfg(feature = "referee")]
pub(crate) fn wall_budget_fault() -> HandlerFault {
    let refusal = wall_budget_refusal();
    HandlerFault::Refused {
        code: refusal.code.as_str().to_owned(),
        fields: RefusalFields::of(&refusal),
    }
}

#[derive(Default)]
struct ProcessUsage {
    cpu_us: u64,
    rss: u64,
}

fn parse_ps_time_seconds(raw: &str) -> Option<f64> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    let (days, hms) = match trimmed.split_once('-') {
        Some((d, rest)) => {
            if d.is_empty() || !d.bytes().all(|b| b.is_ascii_digit()) {
                return None;
            }
            (d.parse::<u64>().ok()? as f64, rest)
        }
        None => (0.0, trimmed),
    };
    let mut count = 0usize;
    let hms_secs = hms.split(':').try_fold(0.0_f64, |sum, part| {
        count += 1;
        let v = part.parse::<f64>().ok()?;
        if !v.is_finite() || v < 0.0 {
            return None;
        }
        Some(sum * 60.0 + v)
    })?;
    if !(2..=3).contains(&count) {
        return None;
    }
    let total = days * 86_400.0 + hms_secs;
    (total.is_finite() && total >= 0.0).then_some(total)
}

fn process_usage() -> ProcessUsage {
    // The process is long lived on MCP. Charge the CPU delta, not all of
    // its previous work. ps reports cumulative CPU time and KiB on both hosts.
    let Ok(out) = std::process::Command::new("ps")
        .args(["-o", "time=,rss=", "-p", &std::process::id().to_string()])
        .env("LC_ALL", "C")
        .output()
    else {
        return ProcessUsage::default();
    };
    let line = String::from_utf8_lossy(&out.stdout);
    let mut parts = line.split_whitespace();
    let seconds = parts
        .next()
        .and_then(parse_ps_time_seconds)
        .unwrap_or_default();
    #[cfg_attr(not(target_os = "linux"), expect(unused_mut))]
    let mut rss = parts
        .next()
        .and_then(|r| r.parse::<u64>().ok())
        .unwrap_or(0)
        .saturating_mul(1024);
    #[cfg(target_os = "linux")]
    if let Ok(info) = std::fs::read_to_string("/proc/self/status")
        && let Some(kib) = info.lines().find_map(|line| {
            line.strip_prefix("VmHWM:")?
                .split_whitespace()
                .next()?
                .parse::<u64>()
                .ok()
        })
    {
        rss = rss.max(kib.saturating_mul(1024));
    }
    let cpu_us_f = seconds * 1_000_000.0;
    let cpu_us = if !cpu_us_f.is_finite() || cpu_us_f < 0.0 {
        0
    } else if cpu_us_f >= u64::MAX as f64 {
        u64::MAX
    } else {
        cpu_us_f as u64
    };
    ProcessUsage { cpu_us, rss }
}

fn duration_wall_s_upper(duration: &str) -> u64 {
    let parsed = duration
        .split_once('/')
        .and_then(|(n, d)| {
            let num = n.trim().parse::<f64>().ok()?;
            let den = d.trim().parse::<f64>().ok()?;
            if !num.is_finite() || !den.is_finite() || den <= 0.0 || num < 0.0 {
                return None;
            }
            Some(num / den)
        })
        .or_else(|| {
            let v = duration.trim().parse::<f64>().ok()?;
            (v.is_finite() && v >= 0.0).then_some(v)
        });
    match parsed {
        Some(s) if s.is_infinite() && s.is_sign_positive() => u64::MAX,
        Some(s) if s.is_finite() && s >= 0.0 => {
            let scaled = (s * 60.0).ceil();
            if !scaled.is_finite() || scaled >= u64::MAX as f64 {
                u64::MAX
            } else {
                60_u64.saturating_add(scaled as u64)
            }
        }
        // Malformed, negative, or zero-denominator durations are rejected by the handler;
        // fall back to the 2s default upper bound rather than masking NaN to 0s.
        _ => 60_u64.saturating_add(120),
    }
}

#[cfg(feature = "referee")]
const BATCH_WORKER_BYTES: u64 = GIB / 8;

/// Read the same requested pool width for admission and for the batch runner.
/// Explicit values are never reduced. The handler refuses values above E0.
#[cfg(feature = "referee")]
fn batch_workers(args: &Tree) -> usize {
    args.get("workers").and_then(Tree::as_int53).map_or_else(
        || {
            std::thread::available_parallelism()
                .map_or(1, usize::from)
                .min(frob_fsim::referee::batch::MAX_WORKERS)
        },
        |n| usize::try_from(n).unwrap_or(usize::MAX),
    )
}

/// One scene per worker. Charge one load per wave in addition to stepping.
/// Even a sub-second episode has a nonzero cost, so the wall limit bounds
/// the number of rows before we allocate the output.
#[cfg(feature = "referee")]
fn batch_demand(args: &Tree) -> Demand {
    let designs = args.get("designs").and_then(Tree::as_array);
    let field = if designs.is_some() {
        "worlds_per_design"
    } else {
        "worlds"
    };
    let per = args.get(field).and_then(Tree::as_int53).unwrap_or(1);
    let total = (designs.map_or(1, <[Tree]>::len) as u64)
        .saturating_mul(u64::try_from(per).unwrap_or(u64::MAX));
    let cores = u32::try_from(batch_workers(args)).unwrap_or(u32::MAX);
    let waves = total.div_ceil(u64::from(cores.max(1)));
    let seconds = args.get("seconds").and_then(Tree::as_str).unwrap_or("2");
    let wave_s = duration_wall_s_upper(seconds)
        .saturating_sub(60)
        .saturating_add(1);
    Demand {
        scope: "adhoc".into(),
        machine: machine(),
        cores,
        devices: vec![0],
        memory_bytes: GIB.saturating_add(u64::from(cores).saturating_mul(BATCH_WORKER_BYTES)),
        wall_s_upper: 60_u64.saturating_add(wave_s.saturating_mul(waves)),
    }
}

/// Refuse an excessive width even on retries. A replay needs no new time
/// reservation, so the wall estimate applies only when a solve is needed.
#[cfg(feature = "referee")]
pub(crate) fn checked_batch_workers(args: &Tree, solving: bool) -> Result<usize, Box<Refusal>> {
    use frob_core::envelope::{needed_class, refused};
    use frob_core::envelope_escrow::EnvelopeLimits;

    let limits = EnvelopeLimits::e0_default();
    let demand = batch_demand(args);
    let pointer = if demand.cores == 0 || demand.cores > limits.cores {
        "/workers"
    } else if solving && demand.wall_s_upper > limits.wall_s_per_run {
        if args.get("designs").is_some() {
            "/worlds_per_design"
        } else {
            "/worlds"
        }
    } else {
        return Ok(demand.cores as usize);
    };
    Err(refused(
        &demand,
        pointer,
        format!(
            "E0 memory={} GiB cores={} devices={} wall={} s, reduce workers or world steps",
            limits.mem_gib, limits.cores, limits.devices, limits.wall_s_per_run
        ),
        needed_class(&demand, 0, registries(None).decision()),
        None,
        limits.wall_s_per_run,
    ))
}

// Until the device estimator arrives the one-world M0 referee reserves
// two cores, one device and 1 GiB. Allow one minute of setup and one minute
// per simulated second. Never round the upper end down to a point estimate.
fn referee_demand(r: &ResolvedRequest) -> Demand {
    let duration = r.args.get("seconds").and_then(Tree::as_str).unwrap_or("2");
    #[cfg(feature = "referee")]
    if r.verb == "sim.run" && r.args.get("tier").and_then(Tree::as_str) == Some("batch-cpu") {
        return batch_demand(&r.args);
    }
    let wall_s_upper = if r.verb == "control.symmetry" {
        // The four-contact Jacobian checks use at most 256 implicit
        // steps. Allow a full second per step after ledger setup.
        60 + 256
    } else if r.verb == "eval.run" || (r.verb == "sim.run" && r.args.get("task").is_some()) {
        // Single-task referee. Bound the setup plus all worlds, including
        // the mirrored contact replay and per-world ledger records. Unknown
        // tasks take the larger allowance and are rejected by the handler.
        let worlds = r
            .args
            .get("worlds")
            .and_then(Tree::as_int53)
            .and_then(|x| u64::try_from(x).ok())
            .unwrap_or(1)
            .max(1);
        let allowance = if r.args.get("task").and_then(Tree::as_str) == Some("two-latch") {
            worlds.div_ceil(20)
        } else {
            worlds
        };
        60_u64.saturating_add(allowance)
    } else {
        duration_wall_s_upper(duration)
    };
    Demand {
        scope: "adhoc".into(),
        machine: machine(),
        memory_bytes: GIB,
        cores: 2,
        devices: vec![0],
        wall_s_upper,
    }
}

pub(crate) fn start(
    r: &ResolvedRequest,
    token: Option<&str>,
    root: Option<&Path>,
    session: Option<&Mutex<SessionBudget>>,
    store_path: Option<&Path>,
) -> Result<LocalRun, Error> {
    let meter = match store_path {
        Some(path) => Meter::at(path),
        None => Meter::for_process(),
    };
    let admission = admit_run(
        &meter,
        RunInputs {
            demand: referee_demand(r),
            job: &r.digest.to_hex(),
            registries: &registries(root),
            token,
            citation: r.common.envelope_scope.as_deref(),
            fit: None,
            session,
        },
    )?;
    let control = Arc::new(AdmissionControl::new(admission.deadline));
    Ok(LocalRun {
        meter,
        control,
        admission,
        initial: process_usage(),
    })
}

pub(crate) fn refusal(verb: &str, r: &Refusal) -> Result<Envelope, DispatchError> {
    let mut r = r.clone();
    let scratch = r.detail.as_deref() == Some("scratch-approval");
    if scratch {
        r.detail = None;
    }
    let mut env = Envelope::from_refusal(verb, &r, Cost::ZERO).map_err(DispatchError::Envelope)?;
    if scratch {
        let fields = state::obj([("scratch_verdict", state::text("admitted"))]);
        env = env
            .with_delta(JsonBody::from_term(&fields).map_err(DispatchError::Envelope)?)
            .map_err(DispatchError::Envelope)?;
    }
    Ok(env)
}

impl LocalRun {
    pub(crate) fn finish(
        self,
        cx: &DispatchCx,
        mut env: Envelope,
    ) -> Result<Envelope, DispatchError> {
        let outcome = match self.control.decision() {
            TerminalDecision::PublishedCompleted if env.ok() => Outcome::Completed,
            TerminalDecision::PublishedCancelled if env.ok() => Outcome::Cancelled,
            TerminalDecision::PublishedCompleted
            | TerminalDecision::PublishedCancelled
            | TerminalDecision::Failed => Outcome::Failed,
            #[cfg(feature = "referee")]
            TerminalDecision::BudgetStopped => Outcome::TimedOut,
            TerminalDecision::Pending => {
                if self.control.is_expired() {
                    Outcome::TimedOut
                } else if cx.caller_cancelled() {
                    Outcome::Cancelled
                } else if env.ok() {
                    Outcome::Completed
                } else {
                    Outcome::Failed
                }
            }
        };
        let usage = process_usage();
        let description = self.admission.description();
        let invalid = self.admission.invalid_token;
        let row = self
            .admission
            .finish(
                &self.meter,
                outcome,
                usage.cpu_us.saturating_sub(self.initial.cpu_us),
                usage.rss.max(self.initial.rss),
            )
            .map_err(|e| DispatchError::Protocol(e.to_string()))?;
        if outcome == Outcome::TimedOut {
            env = refusal(env.verb(), &wall_budget_refusal())?;
        }
        if invalid {
            env = env.with_warning(
                Warning::new("envelope-token", "invalid").map_err(DispatchError::Envelope)?,
            );
        }
        let fields = state::obj([
            ("compute", description),
            ("envelope_meter", row.unwrap_or(Tree::Null)),
        ]);
        env.with_delta(JsonBody::from_term(&fields).map_err(DispatchError::Envelope)?)
            .map_err(DispatchError::Envelope)
    }
}

#[cfg(test)]
mod tests {
    use super::{duration_wall_s_upper, parse_ps_time_seconds};

    #[test]
    fn ps_time_parses_days_hours_minutes_seconds() {
        assert_eq!(parse_ps_time_seconds("00:12.50"), Some(12.5));
        assert_eq!(parse_ps_time_seconds("01:02:03"), Some(3723.0));
        assert_eq!(parse_ps_time_seconds("1-02:03:04"), Some(93_784.0));
        assert_eq!(parse_ps_time_seconds("2-00:00:00.25"), Some(172_800.25));
        assert_eq!(parse_ps_time_seconds("-1-00:00:01"), None);
        assert_eq!(parse_ps_time_seconds("NaN:01"), None);
        assert_eq!(parse_ps_time_seconds("42"), None);
    }

    #[test]
    fn duration_wall_s_upper_handles_fractions_overflow_and_invalid_inputs() {
        assert_eq!(duration_wall_s_upper("2"), 180);
        assert_eq!(duration_wall_s_upper("1/2"), 90);
        assert_eq!(duration_wall_s_upper("0/0"), 180);
        assert_eq!(duration_wall_s_upper("1/0"), 180);
        assert_eq!(duration_wall_s_upper("NaN"), 180);
        assert_eq!(duration_wall_s_upper("-10"), 180);
        assert_eq!(duration_wall_s_upper("1e308"), u64::MAX);
        assert_eq!(duration_wall_s_upper("1e308/1e-10"), u64::MAX);
    }

    #[cfg(feature = "referee")]
    #[test]
    fn batch_capacity_counts_resident_workers_and_charges_each_wave() {
        use super::{BATCH_WORKER_BYTES, GIB, Tree, batch_demand, checked_batch_workers};

        let args = |worlds, workers| {
            let json = format!(r#"{{"worlds":{worlds},"workers":{workers},"seconds":"0.24"}}"#);
            Tree::parse(json.as_bytes()).unwrap()
        };
        let many = args(256, 4);
        let demand = batch_demand(&many);
        assert_eq!(demand.cores, 4);
        assert_eq!(demand.memory_bytes, GIB + 4 * BATCH_WORKER_BYTES);
        assert_eq!(demand.memory_bytes, batch_demand(&args(4, 4)).memory_bytes);
        assert_eq!(demand.wall_s_upper, 60 + 64 * (15 + 1));
        assert_eq!(batch_demand(&args(257, 4)).wall_s_upper, 60 + 65 * (15 + 1));
        assert_eq!(checked_batch_workers(&many, true).unwrap(), 4);
        assert!(checked_batch_workers(&args(256, 1), true).is_err());
        assert_eq!(checked_batch_workers(&args(256, 1), false).unwrap(), 1);
        assert!(checked_batch_workers(&args(256, 9), false).is_err());
    }
}
