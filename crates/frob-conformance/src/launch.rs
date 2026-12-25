//! N36-20 launcher. The resource supervisor is the same one used by
//! scripts/lib/envelope.sh. The ledger is owned by the Rust parent, never
//! held open across an incumbent invocation.
//!
//! ```compile_fail
//! use frob_conformance::launch::{RunLimits, run_admitted};
//! use std::process::Command;
//! fn without_admission(limits: RunLimits) {
//!     run_admitted(Command::new("true"), limits);
//! }
//! ```
use frob_core::envelope::{Admitted, Demand, GIB, Outcome, Permit, US_PER_SECOND, Usage, settle};
use frob_core::registries::ComputeRegistries;
use frob_verbs::envelope::Tree;
use frob_verbs::envelope_meter::{Error, Meter, Ownership, now_us};
use std::ffi::OsStr;
use std::io;
use std::path::PathBuf;
use std::process::Command;
use std::time::Instant;

mod pilot;
#[cfg(test)]
mod tests;

const SUPERVISOR: &str = include_str!("../../../scripts/lib/envelope_guard.py");

fn supervisor() -> io::Result<&'static str> {
    SUPERVISOR
        .split_once("# BEGIN FROB PROCESS SUPERVISOR")
        .and_then(|(_, tail)| tail.split_once('\n'))
        .and_then(|(_, tail)| tail.split_once("# END FROB PROCESS SUPERVISOR"))
        .map(|(python, _)| python)
        .ok_or_else(|| io::Error::other("shared supervisor missing"))
}

#[derive(Debug, Clone)]
pub struct RunLimits {
    pub meter: Meter,
}

#[derive(Debug)]
pub struct Settlement {
    pub exit_code: i32,
    pub row: Result<Tree, Error>,
    pub diagnostic: Option<Error>,
}

// Commands can contain private inputs. Store the identity without disclosing
// arguments or losing boundaries between adjacent strings.
fn command_id(cmd: &Command) -> String {
    // The pilot verifier compares the literal frozen invocation, including
    // its arm and seed. Only this exact public allowlist contains no free
    // arguments, secrets or ambiguous whitespace.
    if pilot::command_matches(cmd) {
        return std::iter::once(cmd.get_program())
            .chain(cmd.get_args())
            .map(OsStr::to_string_lossy)
            .collect::<Vec<_>>()
            .join(" ");
    }
    fn put(bytes: &mut Vec<u8>, arg: &OsStr) {
        let arg = arg.as_encoded_bytes();
        bytes.extend_from_slice(&(arg.len() as u64).to_le_bytes());
        bytes.extend_from_slice(arg);
    }
    let mut bytes = Vec::new();
    for arg in std::iter::once(cmd.get_program()).chain(cmd.get_args()) {
        put(&mut bytes, arg);
    }
    format!("command:{}", frob_core::id::hash_blob(&bytes))
}

pub fn admit_command(
    demand: Demand,
    cmd: &Command,
    request: Option<&str>,
    registries: &ComputeRegistries,
) -> Result<(Admitted, RunLimits), Error> {
    // Check even the command bytes before reserving an amended approval.
    // The command is checked again at the actual launch boundary.
    let meter = if request == Some("R15") || pilot::targets_pilot(cmd) {
        let name = "PILOT-EQUIV-01";
        let check = if request == Some("R15") {
            pilot::check(name, &demand, cmd)
        } else {
            Err("the registered pilot requires --request R15".into())
        };
        check.map_err(|error| {
            let row = registries.record().requests.iter().find(|r| r.id == "R15");
            Error::Refused(frob_core::envelope::refused(
                &demand,
                "request",
                error,
                frob_core::envelope::needed_class(&demand, 0, registries.decision()),
                row,
                3600,
            ))
        })?;
        Meter::for_pilot()?
    } else {
        Meter::for_process()
    };
    let job = command_id(cmd);
    let token = meter.launch(demand, &job, registries, request)?;
    Ok((token, RunLimits { meter }))
}

enum LaunchFault {
    TimedOut,
    State(Error),
}

/// A returned row has already committed. In particular a failed process
/// still spends occupancy and cannot be retried at zero cost.
#[must_use]
pub fn run_admitted(token: Admitted, cmd: Command, limits: RunLimits) -> Settlement {
    let p = token.permit();
    let result = (|| -> Result<(i32, Usage), LaunchFault> {
        let state = limits.meter.ownership(p).map_err(LaunchFault::State)?;
        if state == Ownership::Missing {
            return Err(LaunchFault::State(Error::State(
                "token missing or already settled".into(),
            )));
        }
        if (p.job.starts_with("command:")
            || p.job.starts_with("uv run --offline ")
            || p.metered_pilot.is_some())
            && p.job != command_id(&cmd)
        {
            return Err(LaunchFault::State(Error::State(
                "command differs from the admitted invocation".into(),
            )));
        }
        if let Some(name) = &p.metered_pilot {
            pilot::check(name, &p.demand, &cmd).map_err(|e| LaunchFault::State(Error::State(e)))?;
        } else if pilot::targets_pilot(&cmd) {
            return Err(LaunchFault::State(Error::State(
                "pilot passed without an R15 reservation".into(),
            )));
        }
        if state == Ownership::Expired {
            return Err(LaunchFault::TimedOut);
        }
        guarded(p, &cmd, &limits.meter)
    })();
    let elapsed = now_us().saturating_sub(p.started_us);
    let (exit_code, usage) = match result {
        Ok((code, mut usage)) => {
            usage.wall_us = usage.wall_us.max(elapsed);
            (code, usage)
        }
        Err(LaunchFault::TimedOut) => (
            124,
            Usage {
                outcome: Outcome::TimedOut,
                wall_us: elapsed.max(1),
                core_us: 0,
                peak_memory_bytes: 0,
            },
        ),
        Err(LaunchFault::State(e)) => {
            let failure = settle(
                token,
                Usage {
                    outcome: Outcome::Failed,
                    wall_us: elapsed,
                    core_us: 0,
                    peak_memory_bytes: 0,
                },
            );
            return Settlement {
                exit_code: 125,
                row: limits.meter.append(&failure),
                diagnostic: Some(e),
            };
        }
    };
    let settlement = settle(token, usage);
    Settlement {
        exit_code,
        row: limits.meter.append(&settlement),
        diagnostic: None,
    }
}

fn scratch_output(id: &str) -> io::Result<PathBuf> {
    let mut dir = std::env::var_os("BIG_SCRATCH")
        .filter(|s| !s.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(std::env::temp_dir);
    if dir.is_relative() {
        dir = std::env::current_dir()?.join(dir);
    }
    dir.push(format!("frob-launch-{id}"));
    std::fs::create_dir(&dir)?;
    Ok(dir.join("usage"))
}

fn guard_command(
    p: &Permit,
    cmd: &Command,
    meter: &Meter,
    output: &OsStr,
) -> Result<Command, LaunchFault> {
    let state_err = |e: io::Error| LaunchFault::State(Error::State(e.to_string()));
    let mut child = Command::new("python3");
    let d = &p.demand;
    let declared = d
        .devices
        .iter()
        .map(u32::to_string)
        .collect::<Vec<_>>()
        .join(",");
    if let Some(dir) = cmd.get_current_dir() {
        child.current_dir(dir);
    }
    for (key, value) in cmd.get_envs() {
        if let Some(v) = value {
            child.env(key, v);
        } else {
            child.env_remove(key);
        }
    }
    for key in [
        "CARGO_BUILD_JOBS",
        "RUST_TEST_THREADS",
        "RAYON_NUM_THREADS",
        "OPENBLAS_NUM_THREADS",
        "VECLIB_MAXIMUM_THREADS",
        "OMP_NUM_THREADS",
        "MKL_NUM_THREADS",
        "NUMEXPR_NUM_THREADS",
    ] {
        let threads = std::env::var(key)
            .ok()
            .and_then(|v| v.parse::<u32>().ok())
            .unwrap_or(d.cores)
            .clamp(1, d.cores);
        child.env(key, threads.to_string());
    }
    let caller = std::env::var("FROB_LAUNCH_PARENT")
        .ok()
        .and_then(|v| v.parse::<u32>().ok())
        .filter(|v| *v > 1)
        .unwrap_or_else(std::process::id);
    let store = std::path::absolute(meter.path()).map_err(state_err)?;
    let left = p.declared_left_us(now_us());
    if left == 0 {
        return Err(LaunchFault::TimedOut);
    }
    child
        .args(["-I", "-B", "-c", supervisor().map_err(state_err)?])
        .arg(format!("{:.6}", left as f64 / US_PER_SECOND as f64))
        .arg((d.memory_bytes as f64 / GIB as f64).to_string())
        .arg(output)
        .arg(caller.to_string())
        .arg(cmd.get_program())
        .args(cmd.get_args())
        .env("FROB_ENVELOPE_TOKEN", &p.id)
        .env("FROB_STORE", store)
        .env("FROB_ENVELOPE_CLASS", p.class.as_str())
        .env("FROB_ENVELOPE_CORES", d.cores.to_string())
        .env("FROB_ENVELOPE_WALL_S", d.wall_s_upper.to_string())
        .env(
            "FROB_ENVELOPE_MEM_GIB",
            (d.memory_bytes as f64 / GIB as f64).to_string(),
        )
        .env("FROB_ENVELOPE_DEVICES", d.devices.len().to_string())
        .env("FROB_ENVELOPE_APPROVAL", p.request.as_deref().unwrap_or(""))
        .env("CUDA_VISIBLE_DEVICES", declared)
        .env_remove("FROB_LAUNCH_PARENT")
        .env_remove("FROB_ENVELOPE_NO_RLIMIT_AS");
    Ok(child)
}

fn guarded(p: &Permit, cmd: &Command, meter: &Meter) -> Result<(i32, Usage), LaunchFault> {
    let state_err = |e: io::Error| LaunchFault::State(Error::State(e.to_string()));
    let output = scratch_output(&p.id).map_err(state_err)?;
    let mut guard = guard_command(p, cmd, meter, output.as_os_str())?;
    #[cfg(test)]
    tests::SPAWNS.with(|n| n.set(n.get() + 1));
    let start = Instant::now();
    let status = guard.status().map_err(state_err)?;
    let wall_us = u64::try_from(start.elapsed().as_micros()).unwrap_or(u64::MAX);
    let receipt = std::fs::read_to_string(output).map_err(state_err)?;
    let read = |key: &str| {
        receipt
            .lines()
            .find_map(|s| s.strip_prefix(key))
            .ok_or_else(|| io::Error::other(format!("supervisor omitted {key}")))
    };
    let amount = |key: &str| read(key)?.parse::<u64>().map_err(io::Error::other);
    let exit_code = i32::try_from(amount("EXIT=").map_err(state_err)?)
        .map_err(|e| state_err(io::Error::other(e)))?;
    if status.code() != Some(exit_code) {
        return Err(state_err(io::Error::other("supervisor exit mismatch")));
    }
    let outcome = match read("BREACH_KIND=").map_err(state_err)? {
        "wall_time" => Outcome::TimedOut,
        "memory" => Outcome::LimitBreach,
        "" if amount("CANCELLED=").map_err(state_err)? != 0 => Outcome::Cancelled,
        "" if exit_code == 0 => Outcome::Completed,
        "" => Outcome::Failed,
        _ => return Err(state_err(io::Error::other("unknown supervisor stop"))),
    };
    Ok((
        exit_code,
        Usage {
            wall_us,
            core_us: amount("CORE_US=").map_err(state_err)?,
            peak_memory_bytes: amount("PEAK_RSS_BYTES=").map_err(state_err)?,
            outcome,
        },
    ))
}
