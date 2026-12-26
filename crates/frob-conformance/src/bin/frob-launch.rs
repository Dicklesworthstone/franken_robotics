//! One machine-readable settlement on stdout after the arm's output.
#![allow(clippy::print_stdout, clippy::print_stderr)]

use frob_conformance::launch::{admit_command, run_admitted};
use frob_core::envelope::{Demand, GIB};
use frob_core::refusal::Refusal;
use frob_verbs::envelope::{Cost, Envelope, JsonBody, Tree};
use frob_verbs::envelope_meter::{Error, machine, registries};
use std::collections::BTreeMap;
use std::ffi::OsString;
use std::path::PathBuf;
use std::process::{Command, ExitCode};

const USAGE: &str = "frob-launch --scope <gate:id|campaign:id|pretrain:id|adhoc> [--request ID] --devices N [--device-ids 0,1] --cores C --mem-gib G --wall-s S [--registries-root DIR] [--json] -- CMD [ARG...]";

struct Request {
    demand: Demand,
    cmd: Command,
    root: Option<PathBuf>,
    request: Option<String>,
}

fn parse(args: impl Iterator<Item = OsString>) -> Result<Request, String> {
    let mut args = args.peekable();
    let mut fields = BTreeMap::new();
    while let Some(arg) = args.next() {
        if arg == "--" {
            break;
        }
        if arg == "--json" {
            continue;
        }
        let key = arg.into_string().map_err(|_| "invalid flag")?;
        if !matches!(
            key.as_str(),
            "--scope"
                | "--request"
                | "--devices"
                | "--device-ids"
                | "--cores"
                | "--mem-gib"
                | "--wall-s"
                | "--registries-root"
        ) {
            return Err(format!("unrecognized flag {key}"));
        }
        let value = args
            .next()
            .and_then(|v| v.into_string().ok())
            .filter(|v| !v.is_empty())
            .ok_or_else(|| format!("missing {key} value"))?;
        if fields.insert(key, value).is_some() {
            return Err("duplicate flag".into());
        }
    }
    let mut cmd = Command::new(args.next().ok_or("missing -- CMD")?);
    cmd.args(args);
    let field = |key: &str| fields.get(key).ok_or_else(|| format!("missing {key}"));
    let positive = |key: &str| {
        field(key)?
            .parse::<u64>()
            .ok()
            .filter(|n| *n > 0)
            .ok_or_else(|| format!("invalid {key}"))
    };
    let count = u32::try_from(positive("--devices")?).map_err(|_| "device count overflow")?;
    if count > 65536 {
        return Err("device count overflow".into());
    }
    let devices = if let Some(ids) = fields.get("--device-ids") {
        ids.split(',')
            .map(|s| s.parse::<u32>().map_err(|_| "invalid device id"))
            .collect::<Result<Vec<_>, _>>()?
    } else {
        (0..count).collect()
    };
    let demand = Demand {
        scope: field("--scope")?.clone(),
        machine: machine(),
        devices,
        cores: u32::try_from(positive("--cores")?).map_err(|_| "core count overflow")?,
        memory_bytes: positive("--mem-gib")?
            .checked_mul(GIB)
            .ok_or("memory overflow")?,
        wall_s_upper: positive("--wall-s")?,
    };
    if !demand.valid() || demand.devices.len() != count as usize {
        return Err("invalid scope or device list".into());
    }
    Ok(Request {
        demand,
        cmd,
        request: fields.remove("--request"),
        root: fields
            .remove("--registries-root")
            .map(PathBuf::from)
            .or_else(|| std::env::var_os("FROB_REGISTRIES_ROOT").map(PathBuf::from)),
    })
}

fn refused(mut r: Refusal) -> Result<i32, String> {
    let scratch = r.detail.as_deref() == Some("scratch-approval");
    if scratch {
        r.detail = None;
    }
    let mut envelope =
        Envelope::from_refusal("frob-launch", &r, Cost::ZERO).map_err(|e| e.to_string())?;
    if scratch {
        let delta = Tree::Obj(vec![(
            "scratch_verdict".into(),
            Tree::Str("admitted".into()),
        )]);
        envelope = envelope
            .with_delta(JsonBody::from_term(&delta).map_err(|e| e.to_string())?)
            .map_err(|e| e.to_string())?;
    }
    println!(
        "{}",
        envelope.to_canonical().map_err(|e| e.to_string())?.as_str()
    );
    Ok(4)
}

// E2E fixture. The caller can create only a fresh, isolated directory,
// using synthetic failed jobs on one fixed scratch gate. No invocation
// can initialize, replace or credit an existing meter or a real pilot.
fn synthetic_preload(dir: PathBuf) -> Result<i32, String> {
    use frob_core::envelope::{Outcome, US_PER_SECOND, Usage, settle};
    use frob_core::registries::ComputeRegistries;
    use frob_verbs::envelope_meter::Meter;
    let policy = ComputeRegistries::new(Some(include_str!(
        "../../../../fixtures/envelope-guard/compute_envelope.toml"
    )));
    std::fs::create_dir(&dir).map_err(|e| e.to_string())?;
    let meter = Meter::at(dir.join("ledger.db"));
    for i in 0..12 {
        let seconds = if i == 11 { 1800 } else { 3600 };
        let d = Demand {
            scope: "gate:GATE-SPARK-21".into(),
            machine: "synthetic".into(),
            memory_bytes: GIB,
            cores: 1,
            devices: vec![0],
            wall_s_upper: seconds,
        };
        let t = meter
            .launch(d, "synthetic-preload", &policy, None)
            .map_err(|e| e.to_string())?;
        meter
            .append(&settle(
                t,
                Usage {
                    wall_us: seconds * US_PER_SECOND,
                    core_us: 0,
                    peak_memory_bytes: 0,
                    outcome: Outcome::Failed,
                },
            ))
            .map_err(|e| e.to_string())?;
    }
    let report = meter.snapshot().map_err(|e| e.to_string())?;
    println!(
        "{}",
        report.to_canonical().map_err(|e| e.to_string())?.as_str()
    );
    Ok(0)
}

fn launch(args: impl Iterator<Item = OsString>) -> Result<i32, String> {
    let mut args = args.peekable();
    if args.peek().is_some_and(|arg| arg == "--synthetic-preload") {
        args.next();
        let dir = args.next().ok_or("missing fresh scratch directory")?;
        if args.next().is_some() {
            return Err("preload does not run a command".into());
        }
        return synthetic_preload(dir.into());
    }
    let Request {
        demand,
        cmd,
        root,
        request,
    } = parse(args)?;
    let policy = registries(root.as_deref());
    let (token, limits) = match admit_command(demand, &cmd, request.as_deref(), &policy) {
        Err(Error::Refused(r)) => return refused(*r),
        Err(e) => return Err(e.to_string()),
        Ok(pair) => pair,
    };
    let result = run_admitted(token, cmd, limits);
    if let Some(diag) = result.diagnostic {
        eprintln!("{diag}");
    }
    let row = result.row.map_err(|e| e.to_string())?;
    println!(
        "{}",
        row.to_canonical().map_err(|e| e.to_string())?.as_str()
    );
    Ok(result.exit_code)
}

// Keep the metering process alive long enough to settle on TERM/INT/HUP.
// Rust itself uses no unsafe signal handlers. The launcher PID is retained
// by exec. Standalone launches start a new session; nested launches keep the
// enclosing envelope's session and register the isolated settlement PGID in
// FROB_ENVELOPE_TREE before setpgid so outer RSS metering and teardown own it
// while Phase-1 TERM still lets settlement finish within grace.
#[cfg(unix)]
fn supervise() -> std::io::Error {
    use std::os::unix::process::CommandExt;
    const WATCH: &str = r#"
import os, signal, stat, subprocess, sys, time
requested = 0
signals = (signal.SIGTERM, signal.SIGINT, signal.SIGHUP)
def mark(signum, frame):
    global requested
    if not requested:
        requested = signum
for sig in signals:
    signal.signal(sig, mark)
parent_tree = os.environ.get("FROB_ENVELOPE_TREE", "")
parent_ancestors = os.environ.get("FROB_ENVELOPE_ANCESTORS", "")
parent_outer_sid = os.environ.get("FROB_ENVELOPE_OUTER_SID", "")
nested = bool(
    parent_tree
    and parent_ancestors
    and parent_outer_sid
    and str(os.getsid(0)) != parent_outer_sid
)
tree_fd = None
watch_pid = os.getpid()
if nested:
    if any(ch.isspace() for ch in parent_ancestors):
        print("envelope: cannot register nested settlement group: malformed ancestor chain", file=sys.stderr)
        sys.exit(126)
    try:
        fd = os.open(parent_tree, os.O_WRONLY | os.O_CREAT | os.O_APPEND | os.O_NONBLOCK | os.O_NOFOLLOW, 0o600)
        try:
            info = os.fstat(fd)
            if not stat.S_ISREG(info.st_mode) or info.st_nlink != 1:
                raise OSError("expected a single regular file")
            tree_fd = fd
        except OSError:
            os.close(fd)
            raise
    except OSError as exc:
        print(f"envelope: cannot register nested settlement group: {exc}", file=sys.stderr)
        sys.exit(126)
    # Anchor relative tree metadata before --settling/G2 changes cwd.
    if not os.path.isabs(parent_tree):
        os.environ["FROB_ENVELOPE_TREE"] = os.path.join(os.getcwd(), parent_tree)
def protect_settlement():
    for sig in signals:
        signal.signal(sig, signal.SIG_DFL)
    if requested:
        if tree_fd is not None:
            os.close(tree_fd)
        raise OSError(f"stopped by signal {requested}")
    if os.getppid() != watch_pid:
        if tree_fd is not None:
            os.close(tree_fd)
        raise OSError("watcher gone before exec")
    if nested:
        line = f"{os.getpid()} {parent_ancestors}\n".encode("ascii")
        try:
            if os.write(tree_fd, line) != len(line):
                raise OSError("incomplete nested settlement registration")
        finally:
            os.close(tree_fd)
        os.setpgid(0, 0)
    else:
        os.setsid()
    for sig in signals:
        signal.signal(sig, signal.SIG_IGN)
if requested:
    if tree_fd is not None:
        os.close(tree_fd)
    sys.exit(128 + requested)
os.environ["FROB_LAUNCH_PARENT"] = str(os.getpid())
pass_fds = (tree_fd,) if tree_fd is not None else ()
try:
    p = subprocess.Popen(sys.argv[1:], preexec_fn=protect_settlement, pass_fds=pass_fds)
except (OSError, subprocess.SubprocessError) as exc:
    if requested:
        sys.exit(128 + requested)
    print(f"envelope: cannot launch settlement process: {exc}", file=sys.stderr)
    sys.exit(126)
finally:
    if tree_fd is not None:
        try:
            os.close(tree_fd)
        except OSError:
            pass
        tree_fd = None
expected_sid = os.getsid(0) if nested else p.pid
def pid_owned(pid):
    if pid <= 1 or pid == os.getpid():
        return False
    if sys.platform.startswith("linux") and os.path.isdir("/proc"):
        try:
            with open(f"/proc/{pid}/stat", "r", encoding="ascii", errors="ignore") as fh:
                st = fh.read()
            rp = st.rfind(")")
            if rp < 0:
                return False
            f = st[rp + 2:].split()
            return (
                len(f) >= 4
                and f[0] not in ("Z", "X", "x")
                and int(f[2]) == p.pid
                and int(f[3]) == expected_sid
            )
        except FileNotFoundError:
            return False
        except PermissionError:
            if pid == p.pid:
                raise
            return False
        except (OSError, ValueError):
            return False
    try:
        return os.getpgid(pid) == p.pid and os.getsid(pid) == expected_sid
    except ProcessLookupError:
        return False
    except PermissionError:
        if pid == p.pid:
            raise
        return False
def _load_darwin_libproc():
    if sys.platform != "darwin":
        return None
    try:
        import ctypes as ct
        libc = ct.CDLL(None)
        listpids = libc.proc_listpids
        listpids.argtypes = [ct.c_uint32, ct.c_uint32, ct.c_void_p, ct.c_int]
        listpids.restype = ct.c_int
        return ct, listpids
    except (AttributeError, ImportError, OSError):
        return None
_DARWIN_LIBPROC = _load_darwin_libproc()
def darwin_pgrp_pids():
    if _DARWIN_LIBPROC is None:
        return None
    ct, listpids = _DARWIN_LIBPROC
    count = 32
    while True:
        buf = (ct.c_int * count)()
        nbytes = listpids(2, p.pid, buf, ct.sizeof(buf))
        if nbytes <= 0:
            return [] if p.poll() is not None else None
        if nbytes < ct.sizeof(buf):
            return [int(x) for x in buf[:nbytes // ct.sizeof(ct.c_int)] if x > 1]
        if count >= 65536:
            return None
        count *= 2
def darwin_group_snapshot():
    pids = darwin_pgrp_pids()
    if pids is not None:
        has_zombie = False
        live = []
        for pid in pids:
            if pid_owned(pid):
                live.append(pid)
                continue
            try:
                os.getsid(pid)
                continue
            except ProcessLookupError:
                pass
            except PermissionError:
                continue
            try:
                os.kill(pid, 0)
            except (ProcessLookupError, PermissionError):
                continue
            has_zombie = True
        return has_zombie, live
    has_zombie = False
    live = []
    out = subprocess.check_output(
        ["ps", "-g", str(p.pid), "-o", "pid=,pgid=,stat="],
        stderr=subprocess.DEVNULL,
        text=True,
        timeout=0.25,
    )
    for line in out.splitlines():
        parts = line.split()
        if len(parts) < 3:
            continue
        try:
            pid = int(parts[0])
            pg = int(parts[1])
        except ValueError:
            continue
        if pg != p.pid:
            continue
        if parts[2].startswith("Z"):
            has_zombie = True
        elif pid_owned(pid):
            live.append(pid)
    return has_zombie, live
snapshot_failures = 0
kill_failures = 0
MAX_SNAPSHOT_FAILURES = 3
MAX_KILL_FAILURES = 10
def inconclusive(fallback_err):
    global snapshot_failures
    if p.poll() is not None:
        return
    snapshot_failures += 1
    if snapshot_failures >= MAX_SNAPSHOT_FAILURES:
        raise fallback_err
def take_snapshot(fallback_err):
    try:
        # A readable snapshot may still show only zombies, or a second
        # lookup may time out. Only actual signal delivery clears the count.
        return darwin_group_snapshot()
    except (OSError, subprocess.SubprocessError):
        inconclusive(fallback_err)
        return None
def forward(sig):
    global snapshot_failures, kill_failures
    if p.poll() is not None or not pid_owned(p.pid):
        return
    try:
        os.killpg(p.pid, sig)
        snapshot_failures = 0
        kill_failures = 0
    except ProcessLookupError:
        pass
    except PermissionError as perm_err:
        if p.poll() is not None:
            return
        if sys.platform != "darwin":
            raise
        snap = take_snapshot(perm_err)
        if snap is None:
            return
        has_zombie, live = snap
        if not has_zombie:
            if p.poll() is not None:
                return
            try:
                os.killpg(p.pid, sig)
                snapshot_failures = 0
                kill_failures = 0
                return
            except ProcessLookupError:
                return
            except PermissionError as retry_err:
                if p.poll() is not None:
                    return
                snap = take_snapshot(retry_err)
                if snap is None:
                    return
                has_zombie, live = snap
                if not has_zombie:
                    raise retry_err
        p_perm_err = None
        other_perm_err = None
        p_sent = False
        child_sent = False
        for pid in live:
            if not pid_owned(pid):
                continue
            try:
                os.kill(pid, sig)
                if pid == p.pid:
                    p_sent = True
                else:
                    child_sent = True
            except ProcessLookupError:
                pass
            except PermissionError as exc:
                if pid == p.pid:
                    p_perm_err = exc
                elif pid_owned(pid):
                    other_perm_err = exc
        if p.poll() is not None:
            return
        if p_perm_err is not None:
            raise p_perm_err
        if not p_sent and not child_sent:
            if other_perm_err is not None:
                raise other_perm_err
            if pid_owned(p.pid):
                inconclusive(perm_err)
            return
        snapshot_failures = 0
        if child_sent:
            kill_failures = 0
            return
        if other_perm_err is not None:
            kill_failures += 1
            if kill_failures >= MAX_KILL_FAILURES:
                raise other_perm_err
        else:
            kill_failures = 0
while p.poll() is None:
    if requested:
        forward(requested)
        time.sleep(0.02)
    else:
        time.sleep(0.05)
sys.exit(p.returncode if p.returncode >= 0 else 128 - p.returncode)
"#;
    let exe = match std::env::current_exe() {
        Ok(path) => path,
        Err(e) => return e,
    };
    Command::new("python3")
        .args(["-I", "-B", "-c", WATCH])
        .arg(exe)
        .arg("--settling")
        .args(std::env::args_os().skip(1))
        .exec()
}

fn main() -> ExitCode {
    let mut args = std::env::args_os().skip(1).peekable();
    if args.peek().is_some_and(|s| s == "--help") {
        println!("{USAGE}");
        return ExitCode::SUCCESS;
    }
    #[cfg(unix)]
    if args.peek().is_some_and(|s| s == "--settling") {
        args.next();
    } else {
        eprintln!("frob-launch supervisor failed: {}", supervise());
        return ExitCode::from(125);
    }
    match launch(args) {
        Ok(code) => ExitCode::from(u8::try_from(code).unwrap_or(125)),
        Err(e) => {
            eprintln!("{e}\n{USAGE}");
            ExitCode::from(3)
        }
    }
}
