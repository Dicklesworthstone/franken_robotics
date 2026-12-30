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

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum CpuSample {
    #[cfg(any(target_os = "linux", test))]
    Procfs(u64),
    Ps(u64),
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct ProcessUsage {
    cpu: Option<CpuSample>,
    rss: u64,
    #[cfg(any(target_os = "linux", test))]
    hwm: Option<u64>,
}

impl ProcessUsage {
    fn delta_since(self, initial: Self) -> (u64, u64) {
        // Only subtract CPU readings from the same clock source. Mixing procfs
        // ticks with whole-second `ps` output (or an unavailable baseline) across
        // a fallback transition would fabricate pre-job or lifetime CPU deltas;
        // peak RSS remains valid in bytes across sources.
        let cpu_us = match (initial.cpu, self.cpu) {
            #[cfg(any(target_os = "linux", test))]
            (Some(CpuSample::Procfs(before)), Some(CpuSample::Procfs(after))) => {
                after.saturating_sub(before)
            }
            (Some(CpuSample::Ps(before)), Some(CpuSample::Ps(after))) => {
                after.saturating_sub(before)
            }
            _ => 0,
        };
        // Always include the max resident footprint observed at the start and finish
        // endpoints. Linux `VmHWM` is process-lifetime monotonic, so only credit it
        // when both endpoints reported `VmHWM` and it strictly rose during this
        // invocation; if either sample is missing or unchanged, stay conservative
        // with endpoint RSS so a prior invocation's historical peak never leaks into
        // later jobs on long-lived processes (e.g., `frob-mcp`).
        //
        // Two-sample limitation: without resetting process-wide kernel state
        // (`clear_refs`) or running a background sampler thread, a transient spike
        // that remains at or below an already-elevated process `VmHWM` and frees
        // before finish cannot be distinguished from the stale watermark.
        let endpoint_rss = self.rss.max(initial.rss);
        #[cfg(any(target_os = "linux", test))]
        let peak_rss = match (initial.hwm, self.hwm) {
            (Some(before_hwm), Some(after_hwm)) if after_hwm > before_hwm => {
                endpoint_rss.max(after_hwm)
            }
            _ => endpoint_rss,
        };
        #[cfg(not(any(target_os = "linux", test)))]
        let peak_rss = endpoint_rss;
        (cpu_us, peak_rss)
    }
}

fn parse_unsigned_ascii_u64(raw: &str) -> Option<u64> {
    (!raw.is_empty() && raw.bytes().all(|b| b.is_ascii_digit()))
        .then(|| raw.parse::<u64>().ok())
        .flatten()
}

#[cfg(any(target_os = "linux", test))]
fn parse_signed_ascii_i64(raw: &str) -> Option<i64> {
    let digits = raw.strip_prefix('-').unwrap_or(raw);
    (!digits.is_empty() && digits.bytes().all(|b| b.is_ascii_digit()))
        .then(|| raw.parse::<i64>().ok())
        .flatten()
}

fn parse_ps_time_seconds(raw: &str) -> Option<f64> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    let (days, hms) = match trimmed.split_once('-') {
        Some((d, rest)) => (parse_unsigned_ascii_u64(d)? as f64, rest),
        None => (0.0, trimmed),
    };
    let mut count = 0usize;
    let hms_secs = hms.split(':').try_fold(0.0_f64, |sum, part| {
        count += 1;
        if !part.bytes().next().is_some_and(|b| b.is_ascii_digit()) {
            return None;
        }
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

fn ps_seconds_to_micros(seconds: f64) -> Option<u64> {
    let cpu_us_f = (seconds * 1_000_000.0).round();
    if !cpu_us_f.is_finite() || cpu_us_f < 0.0 {
        None
    } else if cpu_us_f >= u64::MAX as f64 {
        Some(u64::MAX)
    } else {
        Some(cpu_us_f as u64)
    }
}

#[cfg(any(target_os = "linux", test))]
fn parse_proc_stat_cpu_ticks(stat: &[u8]) -> Option<(u64, u64)> {
    let open = stat.iter().position(|&b| b == b'(')?;
    let close = stat.iter().rposition(|&b| b == b')')?;
    if close <= open {
        return None;
    }
    // Kernel `task->comm` inside `(...)` may contain arbitrary non-UTF-8 bytes,
    // spaces, newlines, NULs, or parentheses; skip it as raw bytes and validate
    // only the ASCII PID before `(` and fields after the final `)`.
    let pid_prefix = &stat[..open];
    if !pid_prefix.last().is_some_and(u8::is_ascii_whitespace) {
        return None;
    }
    let pid_raw = std::str::from_utf8(pid_prefix).ok()?.trim();
    let pid = parse_unsigned_ascii_u64(pid_raw)?;
    if pid == 0 {
        return None;
    }
    let rest_bytes = stat.get(close + 1..)?;
    if !rest_bytes.first().is_some_and(u8::is_ascii_whitespace) {
        return None;
    }
    let rest = std::str::from_utf8(rest_bytes).ok()?;
    let mut fields = rest.split_ascii_whitespace();
    let state = fields.next()?;
    if state.len() != 1 || !state.bytes().all(|b| b.is_ascii_alphabetic()) {
        return None;
    }
    // Linux proc(5) fields after `(comm)` start at field 3 (`state`):
    // 4..=8 (`ppid`, `pgrp`, `session`, `tty_nr`, `tpgid`) are signed integers
    // (`tpgid` is often `-1` without a controlling tty);
    // 9..=13 (`flags`, `minflt`, `cminflt`, `majflt`, `cmajflt`) are unsigned;
    // 14=`utime`, 15=`stime` (all threads, user + system; child fields 16/17 ignored).
    for _ in 0..5 {
        parse_signed_ascii_i64(fields.next()?)?;
    }
    for _ in 0..5 {
        parse_unsigned_ascii_u64(fields.next()?)?;
    }
    let utime = parse_unsigned_ascii_u64(fields.next()?)?;
    let stime = parse_unsigned_ascii_u64(fields.next()?)?;
    Some((utime, stime))
}

#[cfg(any(target_os = "linux", test))]
fn ticks_to_micros(utime: u64, stime: u64, ticks_per_sec: u64) -> Option<u64> {
    if ticks_per_sec == 0 {
        return None;
    }
    let total_ticks = u128::from(utime) + u128::from(stime);
    let micros = (total_ticks * u128::from(US_PER_SECOND)) / u128::from(ticks_per_sec);
    Some(u64::try_from(micros).unwrap_or(u64::MAX))
}

#[cfg(any(target_os = "linux", test))]
fn parse_linux_auxv_clk_tck(auxv: &[u8], word_bytes: usize) -> Option<u64> {
    const AT_NULL: u64 = 0;
    const AT_CLKTCK: u64 = 17;
    let pair_bytes = match word_bytes {
        4 => 8,
        8 => 16,
        _ => return None,
    };
    if auxv.len() < pair_bytes || !auxv.len().is_multiple_of(pair_bytes) {
        return None;
    }
    for chunk in auxv.chunks_exact(pair_bytes) {
        let (kind, value) = match word_bytes {
            4 => (
                u64::from(u32::from_ne_bytes(chunk[..4].try_into().ok()?)),
                u64::from(u32::from_ne_bytes(chunk[4..8].try_into().ok()?)),
            ),
            8 => (
                u64::from_ne_bytes(chunk[..8].try_into().ok()?),
                u64::from_ne_bytes(chunk[8..16].try_into().ok()?),
            ),
            _ => return None,
        };
        if kind == AT_NULL {
            break;
        }
        if kind == AT_CLKTCK {
            return (value > 0).then_some(value);
        }
    }
    None
}

#[cfg(any(target_os = "linux", test))]
fn resolve_linux_clock_ticks(
    auxv: Option<&[u8]>,
    word_bytes: usize,
    fallback: impl FnOnce() -> Option<u64>,
) -> Option<u64> {
    if let Some(hz) = auxv.and_then(|bytes| parse_linux_auxv_clk_tck(bytes, word_bytes)) {
        return Some(hz);
    }
    fallback().filter(|&hz| hz > 0)
}

#[cfg(any(target_os = "linux", test))]
fn cached_linux_clock_ticks(
    cache: &std::sync::atomic::AtomicU64,
    resolve: impl FnOnce() -> Option<u64>,
) -> Option<u64> {
    use std::sync::atomic::Ordering;
    let cached = cache.load(Ordering::Acquire);
    if cached > 0 {
        return Some(cached);
    }
    let hz = resolve().filter(|&hz| hz > 0)?;
    // Cache only a positive kernel clock rate so a transient read failure never
    // permanently pins a long-lived process onto `ps` fallback.
    match cache.compare_exchange(0, hz, Ordering::AcqRel, Ordering::Acquire) {
        Ok(_) => Some(hz),
        Err(existing) => Some(existing),
    }
}

#[cfg(any(target_os = "linux", test))]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct ProcStatusMemory {
    rss_bytes: Option<u64>,
    hwm_bytes: Option<u64>,
}

#[cfg(any(target_os = "linux", test))]
fn parse_proc_status_kib_bytes(line: &[u8], prefix: &[u8]) -> Option<u64> {
    let rest = std::str::from_utf8(line.strip_prefix(prefix)?).ok()?;
    let mut parts = rest.split_ascii_whitespace();
    let kib = parse_unsigned_ascii_u64(parts.next()?)?;
    let unit = parts.next();
    if !matches!(unit, Some("kB") | None) || parts.next().is_some() {
        return None;
    }
    Some(kib.saturating_mul(1024))
}

#[cfg(any(target_os = "linux", test))]
fn parse_proc_status_memory(status: &[u8]) -> ProcStatusMemory {
    let mut mem = ProcStatusMemory::default();
    for raw_line in status.split(|&b| b == b'\n') {
        let line = raw_line.strip_suffix(b"\r").unwrap_or(raw_line);
        if mem.rss_bytes.is_none()
            && let Some(bytes) = parse_proc_status_kib_bytes(line, b"VmRSS:")
        {
            mem.rss_bytes = Some(bytes);
        } else if mem.hwm_bytes.is_none()
            && let Some(bytes) = parse_proc_status_kib_bytes(line, b"VmHWM:")
        {
            mem.hwm_bytes = Some(bytes);
        }
    }
    mem
}

#[cfg(any(target_os = "linux", test))]
fn sample_linux_proc_usage(
    stat: Option<&[u8]>,
    status: Option<&[u8]>,
    ticks_per_sec: Option<u64>,
    fallback: impl FnOnce() -> ProcessUsage,
) -> ProcessUsage {
    let native_cpu = stat
        .and_then(parse_proc_stat_cpu_ticks)
        .zip(ticks_per_sec)
        .and_then(|((utime, stime), hz)| ticks_to_micros(utime, stime, hz))
        .map(CpuSample::Procfs);
    let native_mem = status.map(parse_proc_status_memory).unwrap_or_default();
    match (native_cpu, native_mem.rss_bytes) {
        // Happy path: both CPU and current RSS came natively from procfs; keep VmHWM
        // separate for settlement comparison and never invoke `ps` (`ps` cannot supply VmHWM).
        (Some(cpu), Some(rss)) => ProcessUsage {
            cpu: Some(cpu),
            rss,
            hwm: native_mem.hwm_bytes,
        },
        // Rare partial or unavailable procfs fallback: preserve any native CPU, current RSS,
        // and VmHWM readings while letting `ps` fill missing CPU and/or current RSS.
        (cpu, rss) => {
            let ps = fallback();
            ProcessUsage {
                cpu: cpu.or(ps.cpu),
                rss: rss.map_or(ps.rss, |native| native.max(ps.rss)),
                hwm: native_mem.hwm_bytes.or(ps.hwm),
            }
        }
    }
}

#[cfg(target_os = "linux")]
fn linux_clock_ticks_per_second() -> Option<u64> {
    static TICKS_PER_SEC: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    cached_linux_clock_ticks(&TICKS_PER_SEC, || {
        let auxv = std::fs::read("/proc/self/auxv").ok();
        resolve_linux_clock_ticks(auxv.as_deref(), std::mem::size_of::<usize>(), || {
            // Rare fallback if `/proc/self/auxv` is restricted: query `getconf CLK_TCK` once.
            std::process::Command::new("getconf")
                .arg("CLK_TCK")
                .env("LC_ALL", "C")
                .output()
                .ok()
                .filter(|out| out.status.success())
                .and_then(|out| String::from_utf8(out.stdout).ok())
                .and_then(|s| parse_unsigned_ascii_u64(s.trim()))
                .filter(|&hz| hz > 0)
        })
    })
}

#[cfg(target_os = "linux")]
fn linux_process_usage_with_fallback(fallback: impl FnOnce() -> ProcessUsage) -> ProcessUsage {
    let stat = std::fs::read("/proc/self/stat").ok();
    let status = std::fs::read("/proc/self/status").ok();
    let hz = stat.as_ref().and_then(|_| linux_clock_ticks_per_second());
    sample_linux_proc_usage(stat.as_deref(), status.as_deref(), hz, fallback)
}

fn ps_process_usage() -> ProcessUsage {
    // The process is long lived on MCP. Charge the CPU delta, not all of
    // its previous work. ps reports cumulative CPU time and KiB on non-Linux hosts
    // and acts as the rare fallback when Linux procfs is unavailable.
    let Ok(out) = std::process::Command::new("ps")
        .args(["-o", "time=,rss=", "-p", &std::process::id().to_string()])
        .env("LC_ALL", "C")
        .output()
    else {
        return ProcessUsage::default();
    };
    if !out.status.success() {
        return ProcessUsage::default();
    }
    let line = String::from_utf8_lossy(&out.stdout);
    let mut parts = line.split_whitespace();
    let cpu = parts
        .next()
        .and_then(parse_ps_time_seconds)
        .and_then(ps_seconds_to_micros)
        .map(CpuSample::Ps);
    let rss = parts
        .next()
        .and_then(parse_unsigned_ascii_u64)
        .unwrap_or(0)
        .saturating_mul(1024);
    ProcessUsage {
        cpu,
        rss,
        #[cfg(any(target_os = "linux", test))]
        hwm: None,
    }
}

fn process_usage() -> ProcessUsage {
    #[cfg(target_os = "linux")]
    {
        linux_process_usage_with_fallback(ps_process_usage)
    }
    #[cfg(not(target_os = "linux"))]
    {
        ps_process_usage()
    }
}

/// Wall seconds an unoptimized build is allowed per simulated second of one world.
const DEBUG_WALL_S_PER_SIMULATED_S: u32 = 60;

/// The same for an optimized build. On 2026-12-26 one core stepped a standing G1 in 0.34 s per
/// simulated second, and in 1.9 s under the stiffest contact profile (`round-pgs-noslip-stiff`).
/// The rest is room for heavier robots and slower hosts. A run that needs more is not cut off
/// here: an E0 job may use its whole hour whatever its estimate was.
const OPTIMIZED_WALL_S_PER_SIMULATED_S: u32 = 10;

/// As elsewhere in this workspace, a build without debug assertions counts as an optimized one. Where
/// that is wrong, the estimate is too low, and the run still has its hour.
const WALL_S_PER_SIMULATED_S: u32 = if cfg!(debug_assertions) {
    DEBUG_WALL_S_PER_SIMULATED_S
} else {
    OPTIMIZED_WALL_S_PER_SIMULATED_S
};

/// One minute of setup, then `per_simulated_s` wall seconds for each simulated second.
fn duration_wall_s_upper(duration: &str, per_simulated_s: u32) -> u64 {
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
            let scaled = (s * f64::from(per_simulated_s)).ceil();
            if !scaled.is_finite() || scaled >= u64::MAX as f64 {
                u64::MAX
            } else {
                60_u64.saturating_add(scaled as u64)
            }
        }
        // Malformed, negative, or zero-denominator durations are rejected by the handler;
        // fall back to the 2s default upper bound rather than masking NaN to 0s.
        _ => 60 + 2 * u64::from(per_simulated_s),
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
    batch_demand_at(args, WALL_S_PER_SIMULATED_S)
}

#[cfg(feature = "referee")]
fn batch_demand_at(args: &Tree, per_simulated_s: u32) -> Demand {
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
    let wave_s = duration_wall_s_upper(seconds, per_simulated_s)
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

/// Cells run until the budget of their request is spent. Without one a plan stops by itself before the hour is over.
#[cfg(feature = "referee")]
fn cells_demand(r: &ResolvedRequest) -> Demand {
    let budget = r.common.budget.as_ref().and_then(|b| b.get("wall_s"));
    let cores = u32::try_from(batch_workers(&r.args)).unwrap_or(u32::MAX);
    Demand {
        scope: "adhoc".into(),
        machine: machine(),
        cores,
        devices: vec![0],
        memory_bytes: GIB.saturating_add(u64::from(cores).saturating_mul(BATCH_WORKER_BYTES)),
        wall_s_upper: budget
            .and_then(Tree::as_f64)
            .map_or(3600, |s| 120 + s.clamp(0., 3480.).ceil() as u64),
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
// two cores, one device and 1 GiB. Allow one minute of setup and
// `WALL_S_PER_SIMULATED_S`. Never round the upper end down to a point estimate.
fn referee_demand(r: &ResolvedRequest) -> Demand {
    let duration = r.args.get("seconds").and_then(Tree::as_str).unwrap_or("2");
    #[cfg(feature = "referee")]
    if r.args.get("mission").is_some()
        || (r.verb == "eval.run" && r.args.get("cells").is_some())
        || (r.verb == "eval.compare" && r.args.get("design").is_some())
    {
        return cells_demand(r);
    }
    #[cfg(feature = "referee")]
    if r.verb == "sim.run" && r.args.get("tier").and_then(Tree::as_str) == Some("batch-cpu") {
        return batch_demand(&r.args);
    }
    let wall_s_upper = if r.verb == "control.symmetry" {
        // The four-contact Jacobian checks use at most 256 implicit
        // steps. Allow a full second per step after ledger setup.
        60 + 256
    } else if r.verb == "control.synth" {
        // One drive of about 13 simulated seconds, at a minute each. The
        // search for limits drives about 40 more; it ends by itself just
        // before the hour an E0 job is allowed.
        match r.args.get("limits").and_then(Tree::as_str) {
            Some("skip") => 60 + 13 * 60,
            _ => 3600,
        }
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
        duration_wall_s_upper(duration, WALL_S_PER_SIMULATED_S)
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
    fn settle(self, outcome: Outcome) -> Result<Option<Tree>, DispatchError> {
        let (core_us, peak_memory_bytes) = process_usage().delta_since(self.initial);
        self.admission
            .finish(&self.meter, outcome, core_us, peak_memory_bytes)
            .map_err(|e| DispatchError::Protocol(e.to_string()))
    }

    pub(crate) fn finish_cancelled(self) -> Result<(), DispatchError> {
        self.settle(Outcome::Cancelled).map(|_| ())
    }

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
        let description = self.admission.description();
        let invalid = self.admission.invalid_token;
        let row = self.settle(outcome)?;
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
    use super::{
        CpuSample, DEBUG_WALL_S_PER_SIMULATED_S, OPTIMIZED_WALL_S_PER_SIMULATED_S,
        ProcStatusMemory, ProcessUsage, cached_linux_clock_ticks, duration_wall_s_upper,
        parse_linux_auxv_clk_tck, parse_proc_stat_cpu_ticks, parse_proc_status_memory,
        parse_ps_time_seconds, ps_seconds_to_micros, resolve_linux_clock_ticks,
        sample_linux_proc_usage, ticks_to_micros,
    };

    #[test]
    fn ps_time_parses_days_hours_minutes_seconds() {
        assert_eq!(parse_ps_time_seconds("00:12.50"), Some(12.5));
        assert_eq!(parse_ps_time_seconds("01:02:03"), Some(3723.0));
        assert_eq!(parse_ps_time_seconds("1-02:03:04"), Some(93_784.0));
        assert_eq!(parse_ps_time_seconds("2-00:00:00.25"), Some(172_800.25));
        assert_eq!(parse_ps_time_seconds("-1-00:00:01"), None);
        assert_eq!(parse_ps_time_seconds("00:+01"), None);
        assert_eq!(parse_ps_time_seconds("NaN:01"), None);
        assert_eq!(parse_ps_time_seconds("42"), None);
    }

    #[test]
    fn proc_stat_parses_comm_with_spaces_parentheses_and_all_thread_ticks() {
        // Fields 14 (utime) and 15 (stime) are read; waited-child fields 16/17 are ignored.
        assert_eq!(
            parse_proc_stat_cpu_ticks(b"1234 (frob) R 1 2 3 4 5 6 7 8 9 10 15 7 99 88 20 0 4"),
            Some((15, 7))
        );
        assert_eq!(
            parse_proc_stat_cpu_ticks(
                b"42 (my (weird) ) proc (name)) S 1 2 3 4 -1 6 7 8 9 10 123 456 9 9"
            ),
            Some((123, 456))
        );
        assert_eq!(
            parse_proc_stat_cpu_ticks(b"99 ( ) D 1 2 3 4 5 6 7 8 9 10 0 1"),
            Some((0, 1))
        );
        assert_eq!(
            parse_proc_stat_cpu_ticks(b"7 ((a)(b)\n(c)) R 1 2 3 4 5 6 7 8 9 10 50 25"),
            Some((50, 25))
        );
        // Kernel task->comm can hold raw non-UTF-8 bytes and NULs without breaking ASCII fields.
        assert_eq!(
            parse_proc_stat_cpu_ticks(
                b"55 (raw\xff\xfe\x80\x00(name)) S 1 2 3 4 -1 6 7 8 9 10 31 19 77 66\n"
            ),
            Some((31, 19))
        );
    }

    #[test]
    fn proc_stat_status_auxv_and_tick_conversion_reject_malformed_and_avoid_overflow() {
        for bad_stat in [
            b"".as_slice(),
            b"0 (frob) R 1 2 3 4 5 6 7 8 9 10 1 2",
            b"+1234 (frob) R 1 2 3 4 5 6 7 8 9 10 1 2",
            b"1234(frob) R 1 2 3 4 5 6 7 8 9 10 1 2",
            b"1234 frob R 1 2 3 4 5 6 7 8 9 10 1 2",
            b"1234 (frob R 1 2 3 4 5 6 7 8 9 10 1 2",
            b"1234 )frob( R 1 2 3 4 5 6 7 8 9 10 1 2",
            b"not-a-pid (frob) R 1 2 3 4 5 6 7 8 9 10 1 2",
            b"1234 (frob)R 1 2 3 4 5 6 7 8 9 10 1 2",
            b"1234 (frob) 99 1 2 3 4 5 6 7 8 9 10 1 2",
            b"1234 (frob) RUN 1 2 3 4 5 6 7 8 9 10 1 2",
            b"1234 (frob) R bad 2 3 4 5 6 7 8 9 10 1 2",
            b"1234 (frob) R 1 2 3 4 5 -6 7 8 9 10 1 2",
            b"1234 (frob) R 1 2 3 4 5 6 7 8 9 10 1",
            b"1234 (frob) R 1 2 3 4 5 6 7 8 9 10 -1 2",
            b"1234 (frob) R 1 2 3 4 5 6 7 8 9 10 +1 2",
            b"1234 (frob) R 1 2 3 4 5 6 7 8 9 10 1 2.5",
            b"1234 (frob) R 1 2 3 4 5 6 7 8 9 10 1 2 ) tail",
            b"1234 (frob) R 1 2 3 4 5 6 7 8 9 10 1 2 \xff",
            b"1234 (frob) R 1 2 3 4 5 6 7 8 9 10 18446744073709551616 0",
        ] {
            assert_eq!(parse_proc_stat_cpu_ticks(bad_stat), None, "{bad_stat:?}");
        }

        // Tick conversion rejects zero clock rate, avoids premature u64 add/mul overflow,
        // and saturates cleanly when true microseconds exceed u64::MAX.
        assert_eq!(ticks_to_micros(10, 5, 0), None);
        assert_eq!(
            ticks_to_micros(u64::MAX / 100, 0, 1_000_000),
            Some(u64::MAX / 100)
        );
        assert_eq!(ticks_to_micros(u64::MAX, 0, 1_000_000), Some(u64::MAX));
        assert_eq!(ticks_to_micros(u64::MAX, 1, 2_000_000), Some(1_u64 << 63));
        assert_eq!(ticks_to_micros(u64::MAX - 5, 10, 1_000_000), Some(u64::MAX));
        assert_eq!(ticks_to_micros(u64::MAX, 1, 100), Some(u64::MAX));
        assert_eq!(ticks_to_micros(u64::MAX, u64::MAX, 1), Some(u64::MAX));

        // ELF auxv parsing (both 64-bit and 32-bit word sizes), AT_NULL termination, and guards.
        let encode_auxv_64 = |pairs: &[(u64, u64)]| {
            let mut out = Vec::with_capacity(pairs.len() * 16);
            for &(k, v) in pairs {
                out.extend_from_slice(&k.to_ne_bytes());
                out.extend_from_slice(&v.to_ne_bytes());
            }
            out
        };
        let encode_auxv_32 = |pairs: &[(u32, u32)]| {
            let mut out = Vec::with_capacity(pairs.len() * 8);
            for &(k, v) in pairs {
                out.extend_from_slice(&k.to_ne_bytes());
                out.extend_from_slice(&v.to_ne_bytes());
            }
            out
        };
        let valid_auxv = encode_auxv_64(&[(6, 4096), (17, 100), (0, 0), (0, 0)]);
        assert_eq!(parse_linux_auxv_clk_tck(&valid_auxv, 8), Some(100));
        assert_eq!(
            parse_linux_auxv_clk_tck(&encode_auxv_32(&[(6, 4096), (17, 250), (0, 0)]), 4),
            Some(250)
        );
        assert_eq!(
            parse_linux_auxv_clk_tck(&encode_auxv_64(&[(0, 0), (17, 100)]), 8),
            None
        );
        assert_eq!(
            parse_linux_auxv_clk_tck(&encode_auxv_64(&[(17, 0), (0, 0)]), 8),
            None
        );
        assert_eq!(parse_linux_auxv_clk_tck(&[0u8; 7], 8), None);
        assert_eq!(parse_linux_auxv_clk_tck(&[0u8; 20], 8), None);
        assert_eq!(parse_linux_auxv_clk_tck(&[0u8; 16], 2), None);

        // Clock-rate resolution skips fallback when auxv succeeds, falls back on missing/corrupt
        // auxv, and never poisons the AtomicU64 cache on a transient failure.
        assert_eq!(
            resolve_linux_clock_ticks(Some(&valid_auxv), 8, || {
                panic!("getconf fallback must not run when auxv provides AT_CLKTCK")
            }),
            Some(100)
        );
        assert_eq!(resolve_linux_clock_ticks(None, 8, || Some(250)), Some(250));
        assert_eq!(
            resolve_linux_clock_ticks(Some(&[0u8; 7]), 8, || Some(0)),
            None
        );
        let cache = std::sync::atomic::AtomicU64::new(0);
        assert_eq!(cached_linux_clock_ticks(&cache, || None), None);
        assert_eq!(cached_linux_clock_ticks(&cache, || Some(0)), None);
        assert_eq!(cached_linux_clock_ticks(&cache, || Some(100)), Some(100));
        assert_eq!(
            cached_linux_clock_ticks(&cache, || {
                panic!("cached CLK_TCK must stay latched after first positive resolution")
            }),
            Some(100)
        );

        // Malformed or noisy status lines are ignored; huge KiB values saturate safely.
        let bad_status = b"VmHWM:\t100 MB\nVmRSS:\t-5 kB\nVmRSS:\t+5 kB\nVmRSSExtra:\t999 kB\n  VmRSS:\t999 kB\nVmHWM:\t100 kB extra\nVmRSS:\tabc kB\nVmRSS:\t10 \xff\n";
        assert_eq!(
            parse_proc_status_memory(bad_status),
            ProcStatusMemory::default()
        );
        let huge_status = format!("VmHWM:\t{} kB\nVmRSS:\t{} kB\n", u64::MAX, u64::MAX);
        assert_eq!(
            parse_proc_status_memory(huge_status.as_bytes()),
            ProcStatusMemory {
                rss_bytes: Some(u64::MAX),
                hwm_bytes: Some(u64::MAX),
            }
        );
    }

    #[test]
    fn fractional_cpu_ticks_preserve_subsecond_resolution() {
        assert_eq!(ticks_to_micros(0, 0, 100), Some(0));
        assert_eq!(ticks_to_micros(1, 0, 100), Some(10_000));
        assert_eq!(ticks_to_micros(0, 1, 100), Some(10_000));
        assert_eq!(ticks_to_micros(3, 2, 100), Some(50_000));
        assert_eq!(ticks_to_micros(99, 0, 100), Some(990_000));
        assert_eq!(ticks_to_micros(1, 0, 250), Some(4_000));
        assert_eq!(ticks_to_micros(1, 2, 250), Some(12_000));
        assert_eq!(ticks_to_micros(7, 3, 1_000), Some(10_000));
        assert_eq!(ticks_to_micros(1, 0, 300), Some(3_333));
        assert_eq!(ticks_to_micros(2, 1, 300), Some(10_000));

        // 24-hour day rollover on the `ps` path stays monotone across midnight.
        let before_day = ProcessUsage {
            cpu: parse_ps_time_seconds("23:59:59")
                .and_then(ps_seconds_to_micros)
                .map(CpuSample::Ps),
            rss: 1024,
            hwm: None,
        };
        let after_day = ProcessUsage {
            cpu: parse_ps_time_seconds("1-00:00:00")
                .and_then(ps_seconds_to_micros)
                .map(CpuSample::Ps),
            rss: 2048,
            hwm: None,
        };
        assert_eq!(after_day.delta_since(before_day), (1_000_000, 2048));
    }

    #[test]
    fn proc_status_prefers_high_water_and_keeps_current_rss() {
        let hwm_higher = b"Name:\traw\xff\xfe\x80\r\nVmRSSExtra:\t99999 kB\r\nVmHWM:\t   4096 kB\r\nVmRSS:\t   1024 kB\r\n";
        assert_eq!(
            parse_proc_status_memory(hwm_higher),
            ProcStatusMemory {
                rss_bytes: Some(1024 * 1024),
                hwm_bytes: Some(4096 * 1024),
            }
        );

        let rss_higher = b"VmHWM:\t1024 kB\nVmRSS:\t2048 kB\n";
        assert_eq!(
            parse_proc_status_memory(rss_higher),
            ProcStatusMemory {
                rss_bytes: Some(2048 * 1024),
                hwm_bytes: Some(1024 * 1024),
            }
        );

        let only_rss = b"VmRSS:\t2048 kB\n";
        assert_eq!(
            parse_proc_status_memory(only_rss),
            ProcStatusMemory {
                rss_bytes: Some(2048 * 1024),
                hwm_bytes: None,
            }
        );

        let only_hwm = b"VmHWM:\t3072 kB\n";
        assert_eq!(
            parse_proc_status_memory(only_hwm),
            ProcStatusMemory {
                rss_bytes: None,
                hwm_bytes: Some(3072 * 1024),
            }
        );

        // Settlement keeps endpoint RSS and credits HWM only for an observed rise.
        let prior_peak_start = ProcessUsage {
            cpu: Some(CpuSample::Procfs(10_000)),
            rss: 1024 * 1024,
            hwm: Some(500_000 * 1024),
        };
        let unchanged_old_peak = ProcessUsage {
            cpu: Some(CpuSample::Procfs(20_000)),
            rss: 2048 * 1024,
            hwm: Some(500_000 * 1024),
        };
        assert_eq!(
            unchanged_old_peak.delta_since(prior_peak_start),
            (10_000, 2048 * 1024)
        );
        let rising_peak = ProcessUsage {
            cpu: Some(CpuSample::Procfs(30_000)),
            rss: 1024 * 1024,
            hwm: Some(640_000 * 1024),
        };
        assert_eq!(
            rising_peak.delta_since(prior_peak_start),
            (20_000, 640_000 * 1024)
        );
        let rising_peak_with_higher_rss = ProcessUsage {
            cpu: Some(CpuSample::Procfs(30_000)),
            rss: 700_000 * 1024,
            hwm: Some(640_000 * 1024),
        };
        assert_eq!(
            rising_peak_with_higher_rss.delta_since(prior_peak_start),
            (20_000, 700_000 * 1024)
        );
        let missing_start_hwm = ProcessUsage {
            cpu: Some(CpuSample::Procfs(10_000)),
            rss: 1024 * 1024,
            hwm: None,
        };
        assert_eq!(
            unchanged_old_peak.delta_since(missing_start_hwm),
            (10_000, 2048 * 1024)
        );
        let missing_end_hwm = ProcessUsage {
            cpu: Some(CpuSample::Procfs(20_000)),
            rss: 1536 * 1024,
            hwm: None,
        };
        assert_eq!(
            missing_end_hwm.delta_since(prior_peak_start),
            (10_000, 1536 * 1024)
        );
        assert_eq!(
            missing_end_hwm.delta_since(missing_start_hwm),
            (10_000, 1536 * 1024)
        );
    }

    #[test]
    fn sample_linux_proc_usage_happy_path_fallback_and_deltas() {
        let stat_before = b"123 (worker (1)) R 1 2 3 4 5 6 7 8 9 10 2 1 0 0";
        let stat_after = b"123 (worker (1)) R 1 2 3 4 5 6 7 8 9 10 5 2 0 0";
        let status_before = b"VmHWM:\t4096 kB\nVmRSS:\t2048 kB\n";
        let status_after_same_hwm = b"VmHWM:\t4096 kB\nVmRSS:\t1024 kB\n";
        let status_after_rose_hwm = b"VmHWM:\t6144 kB\nVmRSS:\t1024 kB\n";

        // Happy path reads CPU, current RSS, and HWM natively without calling fallback.
        let before =
            sample_linux_proc_usage(Some(stat_before), Some(status_before), Some(100), || {
                panic!("ps fallback must not run when procfs is readable")
            });
        let after_unchanged = sample_linux_proc_usage(
            Some(stat_after),
            Some(status_after_same_hwm),
            Some(100),
            || panic!("ps fallback must not run when procfs is readable"),
        );
        let after_rose = sample_linux_proc_usage(
            Some(stat_after),
            Some(status_after_rose_hwm),
            Some(100),
            || panic!("ps fallback must not run when procfs is readable"),
        );
        assert_eq!(
            before,
            ProcessUsage {
                cpu: Some(CpuSample::Procfs(30_000)),
                rss: 2048 * 1024,
                hwm: Some(4096 * 1024),
            }
        );
        assert_eq!(
            after_unchanged,
            ProcessUsage {
                cpu: Some(CpuSample::Procfs(70_000)),
                rss: 1024 * 1024,
                hwm: Some(4096 * 1024),
            }
        );
        assert_eq!(
            after_rose,
            ProcessUsage {
                cpu: Some(CpuSample::Procfs(70_000)),
                rss: 1024 * 1024,
                hwm: Some(6144 * 1024),
            }
        );
        // Subsecond delta (40 ms) stays visible; unchanged historical HWM does not leak,
        // so endpoint max RSS (2048 KiB) is reported.
        assert_eq!(after_unchanged.delta_since(before), (40_000, 2048 * 1024));
        // When VmHWM rises during the invocation (even if freed before finish), credit it.
        assert_eq!(after_rose.delta_since(before), (40_000, 6144 * 1024));
        // Reversed or rolled-over counter saturates cleanly at 0 without underflow.
        assert_eq!(before.delta_since(after_unchanged), (0, 2048 * 1024));
        let wrapped_before = ProcessUsage {
            cpu: Some(CpuSample::Procfs(u64::MAX - 5)),
            rss: 1024,
            hwm: None,
        };
        let wrapped_after = ProcessUsage {
            cpu: Some(CpuSample::Procfs(10)),
            rss: 2048,
            hwm: None,
        };
        assert_eq!(wrapped_after.delta_since(wrapped_before), (0, 2048));

        // Partial fallback: unavailable stat keeps native RSS and HWM even if ps is absent
        // or reports lower RSS; settlement still credits a rising native HWM across ps CPU.
        let missing_stat =
            sample_linux_proc_usage(None, Some(status_before), Some(100), || ProcessUsage {
                cpu: Some(CpuSample::Ps(2_000_000)),
                rss: 1024 * 1024,
                hwm: None,
            });
        assert_eq!(
            missing_stat,
            ProcessUsage {
                cpu: Some(CpuSample::Ps(2_000_000)),
                rss: 2048 * 1024,
                hwm: Some(4096 * 1024),
            }
        );
        let missing_stat_rose =
            sample_linux_proc_usage(None, Some(status_after_rose_hwm), Some(100), || {
                ProcessUsage {
                    cpu: Some(CpuSample::Ps(3_000_000)),
                    rss: 1024 * 1024,
                    hwm: None,
                }
            });
        assert_eq!(
            missing_stat_rose.delta_since(missing_stat),
            (1_000_000, 6144 * 1024)
        );
        let missing_stat_and_ps =
            sample_linux_proc_usage(None, Some(status_before), Some(100), ProcessUsage::default);
        assert_eq!(
            missing_stat_and_ps,
            ProcessUsage {
                cpu: None,
                rss: 2048 * 1024,
                hwm: Some(4096 * 1024),
            }
        );

        // Partial fallback: unavailable status keeps native Procfs CPU clock source, uses ps
        // RSS, and stays conservative without charging an unbaselined historical HWM.
        let missing_status =
            sample_linux_proc_usage(Some(stat_after), None, Some(100), || ProcessUsage {
                cpu: Some(CpuSample::Ps(0)),
                rss: 8192 * 1024,
                hwm: None,
            });
        assert_eq!(
            missing_status,
            ProcessUsage {
                cpu: Some(CpuSample::Procfs(70_000)),
                rss: 8192 * 1024,
                hwm: None,
            }
        );
        assert_eq!(missing_status.delta_since(before), (40_000, 8192 * 1024));
        let missing_initial_status =
            sample_linux_proc_usage(Some(stat_before), None, Some(100), || ProcessUsage {
                cpu: Some(CpuSample::Ps(0)),
                rss: 1536 * 1024,
                hwm: None,
            });
        assert_eq!(
            after_unchanged.delta_since(missing_initial_status),
            (40_000, 1536 * 1024)
        );

        // Status with VmRSS only never invokes `ps`; status with VmHWM only fills RSS from `ps`.
        let rss_only = sample_linux_proc_usage(
            Some(stat_before),
            Some(b"VmRSS:\t2048 kB\n"),
            Some(100),
            || panic!("ps fallback must not run when stat and VmRSS are readable"),
        );
        assert_eq!(
            rss_only,
            ProcessUsage {
                cpu: Some(CpuSample::Procfs(30_000)),
                rss: 2048 * 1024,
                hwm: None,
            }
        );
        let hwm_only = sample_linux_proc_usage(
            Some(stat_after),
            Some(b"VmHWM:\t6144 kB\n"),
            Some(100),
            || ProcessUsage {
                cpu: Some(CpuSample::Ps(0)),
                rss: 1024 * 1024,
                hwm: None,
            },
        );
        assert_eq!(
            hwm_only,
            ProcessUsage {
                cpu: Some(CpuSample::Procfs(70_000)),
                rss: 1024 * 1024,
                hwm: Some(6144 * 1024),
            }
        );
        assert_eq!(hwm_only.delta_since(before), (40_000, 6144 * 1024));
        assert_eq!(hwm_only.delta_since(rss_only), (40_000, 2048 * 1024));

        // Full fallback when procfs is completely unavailable still diffs matching `ps` samples.
        let full_fallback_start = sample_linux_proc_usage(None, None, None, || ProcessUsage {
            cpu: Some(CpuSample::Ps(5_000_000)),
            rss: 6144 * 1024,
            hwm: None,
        });
        let full_fallback_end = sample_linux_proc_usage(None, None, None, || ProcessUsage {
            cpu: Some(CpuSample::Ps(7_000_000)),
            rss: 4096 * 1024,
            hwm: None,
        });
        assert_eq!(
            full_fallback_end.delta_since(full_fallback_start),
            (2_000_000, 6144 * 1024)
        );

        // Clock-source change on fallback (Ps <-> Procfs) or unavailable baseline never fabricates
        // pre-job or entire-lifetime CPU deltas, while still preserving peak RSS in bytes.
        let ps_truncated = ProcessUsage {
            cpu: Some(CpuSample::Ps(120_000_000)),
            rss: 3000 * 1024,
            hwm: None,
        };
        let procfs_cumulative = ProcessUsage {
            cpu: Some(CpuSample::Procfs(120_870_000)),
            rss: 5000 * 1024,
            hwm: Some(9000 * 1024),
        };
        assert_eq!(
            procfs_cumulative.delta_since(ps_truncated),
            (0, 5000 * 1024)
        );
        assert_eq!(
            ps_truncated.delta_since(procfs_cumulative),
            (0, 5000 * 1024)
        );
        assert_eq!(
            procfs_cumulative.delta_since(missing_stat_and_ps),
            (0, 9000 * 1024)
        );
        assert_eq!(
            full_fallback_end.delta_since(ProcessUsage::default()),
            (0, 4096 * 1024)
        );
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn live_linux_sample_measures_cpu_and_peak_rss_without_ps() {
        use super::{linux_clock_ticks_per_second, linux_process_usage_with_fallback};

        let auxv = std::fs::read("/proc/self/auxv").expect("readable /proc/self/auxv");
        let auxv_hz = parse_linux_auxv_clk_tck(&auxv, std::mem::size_of::<usize>())
            .expect("AT_CLKTCK present in /proc/self/auxv");
        assert!(auxv_hz > 0);
        assert_eq!(linux_clock_ticks_per_second(), Some(auxv_hz));

        let status = std::fs::read("/proc/self/status").expect("readable status");
        let status_mem = parse_proc_status_memory(&status);
        let status_rss = status_mem.rss_bytes.expect("VmRSS present");
        let status_hwm = status_mem.hwm_bytes.expect("VmHWM present");
        assert!(status_rss > 0);
        assert!(status_hwm > 0);

        let before = linux_process_usage_with_fallback(|| {
            panic!("live Linux process sample must not invoke ps fallback")
        });
        let Some(CpuSample::Procfs(before_cpu_us)) = before.cpu else {
            panic!("expected native procfs CPU sample on live Linux, got {before:?}");
        };
        let before_hwm = before.hwm.expect("VmHWM present on live Linux");
        assert!(before.rss > 0);
        assert!(before_hwm >= status_hwm);

        // Burn bounded CPU on a spawned worker thread while this thread waits on join(),
        // proving all-thread accounting and positive subsecond CPU deltas without ps.
        let started = std::time::Instant::now();
        let mut seed = 1_u64;
        let mut after = before;
        while after.delta_since(before).0 == 0
            && started.elapsed() < std::time::Duration::from_secs(2)
        {
            let start_seed = seed;
            let worker = std::thread::spawn(move || {
                let mut x = start_seed;
                for i in 0..4_000_000_u64 {
                    x = std::hint::black_box(
                        x.wrapping_mul(6_364_136_223_846_793_005)
                            .wrapping_add(i | 1),
                    );
                }
                x
            });
            seed ^= worker.join().expect("worker thread completed");
            after = linux_process_usage_with_fallback(|| {
                panic!("live Linux process sample must not invoke ps fallback")
            });
        }
        std::hint::black_box(seed);

        let Some(CpuSample::Procfs(after_cpu_us)) = after.cpu else {
            panic!("expected native procfs CPU sample on live Linux, got {after:?}");
        };
        let after_hwm = after.hwm.expect("VmHWM present on live Linux");
        assert!(after_cpu_us >= before_cpu_us);
        assert!(after_hwm >= before_hwm);
        let (cpu_delta, peak_rss) = after.delta_since(before);
        assert!(
            cpu_delta > 0,
            "expected positive subsecond CPU delta on live Linux (before={before:?}, after={after:?}, hz={auxv_hz})"
        );
        let endpoint_rss = before.rss.max(after.rss);
        assert!(endpoint_rss > 0);
        if after_hwm > before_hwm {
            assert_eq!(peak_rss, endpoint_rss.max(after_hwm));
        } else {
            assert_eq!(peak_rss, endpoint_rss);
        }
    }

    #[test]
    fn duration_wall_s_upper_handles_fractions_overflow_and_invalid_inputs() {
        for (per_s, two, half) in [
            (DEBUG_WALL_S_PER_SIMULATED_S, 180, 90),
            (OPTIMIZED_WALL_S_PER_SIMULATED_S, 80, 65),
        ] {
            assert_eq!(duration_wall_s_upper("2", per_s), two);
            assert_eq!(duration_wall_s_upper("1/2", per_s), half);
            for invalid in ["0/0", "1/0", "NaN", "-10"] {
                assert_eq!(duration_wall_s_upper(invalid, per_s), two, "{invalid}");
            }
            assert_eq!(duration_wall_s_upper("1e308", per_s), u64::MAX);
            assert_eq!(duration_wall_s_upper("1e308/1e-10", per_s), u64::MAX);
        }
    }

    #[cfg(feature = "referee")]
    #[test]
    fn an_optimized_build_admits_a_thousand_robots_for_two_seconds() {
        let args = |worlds: u32| {
            let json = format!(
                r#"{{"designs":["g1"],"worlds_per_design":{worlds},"workers":8,"seconds":"2"}}"#
            );
            super::Tree::parse(json.as_bytes()).expect("batch arguments")
        };
        let hour = frob_core::envelope_escrow::EnvelopeLimits::e0_default().wall_s_per_run;
        // 125 waves of 21 s: 2 s at 10 each and one for loading.
        let optimized = super::batch_demand_at(&args(1000), OPTIMIZED_WALL_S_PER_SIMULATED_S);
        assert_eq!(optimized.wall_s_upper, 60 + 125 * 21);
        assert!(optimized.wall_s_upper <= hour);
        // Still bounded: ten times as many do not fit, and neither does the thousand in a debug build.
        let more = super::batch_demand_at(&args(10_000), OPTIMIZED_WALL_S_PER_SIMULATED_S);
        assert!(more.wall_s_upper > hour);
        let debug = super::batch_demand_at(&args(1000), DEBUG_WALL_S_PER_SIMULATED_S);
        assert!(debug.wall_s_upper > hour);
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
