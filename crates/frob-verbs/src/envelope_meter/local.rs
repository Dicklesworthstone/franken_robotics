//! Narrow bridge to in-process Dispatch. Runs and requested landing
//! simulations are metered. Static reads and schema errors remain free.
use super::*;
use crate::dispatch::{DispatchCx, DispatchError, ResolvedRequest, SessionBudget};
use crate::envelope::{Cost, Envelope, JsonBody, Warning};
use frob_core::envelope::{GIB, Outcome};
use frob_core::refusal::{RefusalCode, Repair, RetryPolicy};
use std::sync::Mutex;
use std::time::Instant;

pub(crate) struct LocalRun {
    pub admission: AdmittedRun,
    meter: Meter,
    initial: ProcessUsage,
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

// Until the device estimator arrives the one-world M0 referee reserves
// two cores, one device and 1 GiB. Allow one minute of setup and one minute
// per simulated second. Never round the upper end down to a point estimate.
fn referee_demand(r: &ResolvedRequest) -> Demand {
    let duration = r.args.get("seconds").and_then(Tree::as_str).unwrap_or("2");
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
) -> Result<LocalRun, Error> {
    #[cfg(feature = "referee")]
    if r.verb == "control.symmetry" {
        crate::handlers::check_event_budget(r).map_err(Error::Refused)?;
    }
    let meter = Meter::for_process();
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
    Ok(LocalRun {
        meter,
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
        let outcome = if Instant::now() >= self.admission.deadline {
            Outcome::TimedOut
        } else if cx.is_cancelled() {
            Outcome::Cancelled
        } else if env.ok() {
            Outcome::Completed
        } else {
            Outcome::Failed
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
            env = refusal(
                env.verb(),
                &Refusal::new(
                    RefusalCode::FrobRef702,
                    "run stopped at its wall limit",
                    "/budget/wall_seconds",
                    "deadline",
                    "within admitted wall limit",
                    "s",
                    RetryPolicy::AfterChange,
                    vec![Repair::new("Reduce the duration and submit with a new key")],
                ),
            )?;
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
}
