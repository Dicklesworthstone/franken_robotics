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
        .unwrap_or_default()
        .split(':')
        .try_fold(0.0, |sum, v| Some(sum * 60.0 + v.parse::<f64>().ok()?))
        .unwrap_or_default();
    let mut rss = parts
        .next()
        .and_then(|r| r.parse::<u64>().ok())
        .unwrap_or(0)
        * 1024;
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
    ProcessUsage {
        cpu_us: (seconds * 1_000_000.0) as u64,
        rss,
    }
}

// Until the device estimator arrives the one-world M0 referee reserves
// two cores, one device and 1 GiB. Allow one minute of setup and one minute
// per simulated second. Never round the upper end down to a point estimate.
fn referee_demand(r: &ResolvedRequest) -> Demand {
    let duration = r.args.get("seconds").and_then(Tree::as_str).unwrap_or("2");
    let seconds = duration
        .split_once('/')
        .and_then(|(n, d)| Some(n.parse::<f64>().ok()? / d.parse::<f64>().ok()?))
        .or_else(|| duration.parse::<f64>().ok())
        .unwrap_or(2.0);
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
        60_u64.saturating_add((seconds * 60.0).ceil() as u64)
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
