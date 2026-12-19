# BEGIN FROB PROCESS SUPERVISOR (also embedded by frob-launch)
import os
import resource
import shutil
import signal
import subprocess
import sys
import time

wall_limit_s = float(sys.argv[1])
mem_limit_gib = float(sys.argv[2])
res_file = sys.argv[3]
caller_pid = int(sys.argv[4])
def command_argv(args):
    """Resolve one explicitly requested executable, preserving argv boundaries."""
    if not args or not args[0]:
        raise FileNotFoundError("missing command")
    executable = shutil.which(args[0])
    if executable is None:
        if os.path.dirname(args[0]) and os.path.exists(args[0]):
            raise PermissionError(args[0])
        raise FileNotFoundError(args[0])
    return [os.path.abspath(executable), *args[1:]]

mem_limit_bytes = int(mem_limit_gib * 1024 * 1024 * 1024)
orig_ppid = os.getppid()
my_pgid = os.getpgrp()

def pid_alive(pid):
    if pid <= 1:
        return True
    try:
        os.kill(pid, 0)
        return True
    except ProcessLookupError:
        return False
    except PermissionError:
        return True

_PAGE_SIZE = os.sysconf("SC_PAGE_SIZE") if hasattr(os, "sysconf") else 4096
sampling_cpu = 0.0

def children_cpu_seconds():
    usage = resource.getrusage(resource.RUSAGE_CHILDREN)
    return usage.ru_utime + usage.ru_stime

def pgrp_rss_and_alive(pgid, timeout_s=1.0):
    global sampling_cpu
    if pgid <= 1 or pgid == my_pgid:
        return 0, False
    # Linux: walk /proc directly (zero subprocess forks, exact pgid match).
    if sys.platform.startswith("linux") and os.path.isdir("/proc"):
        total_bytes = 0
        alive = False
        try:
            entries = os.listdir("/proc")
        except OSError:
            entries = []
        for name in entries:
            if not name.isdigit():
                continue
            try:
                with open(f"/proc/{name}/stat", "r", encoding="ascii", errors="ignore") as fh:
                    stat = fh.read()
                rp = stat.rfind(")")
                if rp < 0:
                    continue
                fields = stat[rp + 2:].split()
                if len(fields) < 3 or int(fields[2]) != pgid:
                    continue
                if fields[0] == "Z":
                    continue
                alive = True
                with open(f"/proc/{name}/statm", "r", encoding="ascii", errors="ignore") as fh:
                    sm = fh.read().split()
                if len(sm) >= 2:
                    total_bytes += int(sm[1]) * _PAGE_SIZE
            except (OSError, ValueError):
                continue
        return total_bytes, alive
    # macOS: query only the target process group (avoids scanning thousands of unrelated PIDs).
    ps_cmd = (
        ["ps", "-g", str(pgid), "-o", "pid=,pgid=,rss="]
        if sys.platform == "darwin"
        else ["ps", "-eo", "pid=,pgid=,rss="]
    )
    # Darwin's ps sampler is our own child, outside the metered group.
    # Popen polls the command outside this interval, so only the reaped
    # sampler contributes CPU here.
    begin_cpu = children_cpu_seconds()
    try:
        out = subprocess.check_output(
            ps_cmd,
            stderr=subprocess.DEVNULL,
            text=True,
            timeout=max(0.05, float(timeout_s)),
        )
    except Exception:
        return 0, False
    finally:
        sampling_cpu += children_cpu_seconds() - begin_cpu
    total_kib = 0
    alive = False
    for line in out.splitlines():
        parts = line.split()
        if len(parts) < 3:
            continue
        try:
            _p = int(parts[0])
            pg = int(parts[1])
            rss = int(parts[2])
        except ValueError:
            continue
        if pg == pgid:
            alive = True
            total_kib += rss
    return total_kib * 1024, alive

def kill_owned_pgrp(pgid, proc_ref=None, grace_s=0.35):
    if pgid <= 1 or pgid == my_pgid:
        return
    pgrp_denied = False
    try:
        os.killpg(pgid, signal.SIGTERM)
    except ProcessLookupError:
        if proc_ref is not None:
            proc_ref.poll()
        return
    except PermissionError:
        pgrp_denied = True
        if proc_ref is not None and proc_ref.poll() is None:
            try:
                proc_ref.send_signal(signal.SIGTERM)
            except OSError:
                return
        else:
            return
    deadline = time.monotonic() + grace_s
    while time.monotonic() < deadline:
        proc_exited = proc_ref is not None and proc_ref.poll() is not None
        if pgrp_denied:
            if proc_ref is None or proc_exited:
                return
        else:
            try:
                os.killpg(pgid, 0)
            except ProcessLookupError:
                return
            except PermissionError:
                pgrp_denied = True
                if proc_ref is None or proc_exited:
                    return
        time.sleep(0.02)
    if not pgrp_denied:
        try:
            os.killpg(pgid, signal.SIGKILL)
        except ProcessLookupError:
            pass
        except PermissionError:
            pgrp_denied = True
    if pgrp_denied and proc_ref is not None and proc_ref.poll() is None:
        try:
            proc_ref.kill()
        except OSError:
            pass
    if proc_ref is not None:
        try:
            proc_ref.wait(timeout=0.2)
        except Exception:
            pass

def child_preexec():
    os.setsid()
    # A metered launch constrains even programs that ignore BLAS thread
    # limits, without expanding the CPU set provided by the worker.
    if "FROB_ENVELOPE_TOKEN" in os.environ and hasattr(os, "sched_setaffinity"):
        allowed = sorted(os.sched_getaffinity(0))
        os.sched_setaffinity(0, allowed[:int(os.environ["FROB_ENVELOPE_CORES"])])
    # Resident-memory sampling below is the primary enforcement on both Linux and
    # macOS so memory kills are always logged as a breach with observed RSS.
    # On Linux keep RLIMIT_AS only as a looser backstop (at least 2x the limit,
    # and >= limit + 512 MiB) so virtual-address overhead cannot trigger an
    # unlogged MemoryError while RSS is still below mem_limit_bytes.
    if sys.platform.startswith("linux") and os.environ.get("FROB_ENVELOPE_NO_RLIMIT_AS") != "1":
        try:
            _soft, hard = resource.getrlimit(resource.RLIMIT_AS)
            cap = max(mem_limit_bytes * 2, mem_limit_bytes + 512 * 1024 * 1024)
            if hard != resource.RLIM_INFINITY and cap > hard:
                cap = hard
            resource.setrlimit(resource.RLIMIT_AS, (cap, hard))
        except (ValueError, OSError):
            pass

t0 = time.monotonic()
proc = None
child_pgid = 0
breach_kind = ""
breach_obs = ""
breach_thr = ""
breach_unit = ""
peak_rss_bytes = 0
signal_received = 0
exit_code = 0

def on_signal(signum, _frame):
    global signal_received
    # Poll handles cleanup once. Running wait() inside a signal handler
    # could interrupt Popen.poll() while it holds its own waitpid lock.
    if not signal_received:
        signal_received = signum

signal.signal(signal.SIGTERM, on_signal)
signal.signal(signal.SIGINT, on_signal)
signal.signal(signal.SIGHUP, on_signal)

try:
    proc = subprocess.Popen(command_argv(sys.argv[5:]), shell=False, preexec_fn=child_preexec)
    child_pgid = proc.pid
except FileNotFoundError:
    exit_code = 127
    breach_kind = ""
except PermissionError:
    exit_code = 126
    breach_kind = ""
except Exception:
    exit_code = 126

if proc is not None:
    last_rss_sample = 0.0
    while True:
        if signal_received:
            kill_owned_pgrp(child_pgid, proc, grace_s=0.35)
            try:
                proc.wait(timeout=0.5)
            except Exception:
                pass
            exit_code = 128 + signal_received
            break

        # Parent-death detection (covers SIGTERM/SIGKILL of calling shell).
        if os.getppid() != orig_ppid or not pid_alive(caller_pid):
            kill_owned_pgrp(child_pgid, proc, grace_s=0.35)
            try:
                proc.wait(timeout=0.5)
            except Exception:
                pass
            exit_code = 143
            break

        rc = proc.poll()
        now = time.monotonic()
        elapsed = now - t0

        if rc is None and elapsed >= wall_limit_s:
            breach_kind = "wall_time"
            breach_obs = f"{elapsed:.3f}"
            breach_thr = f"{wall_limit_s:g}"
            breach_unit = "s"
            kill_owned_pgrp(child_pgid, proc, grace_s=0.35)
            try:
                proc.wait(timeout=0.5)
            except Exception:
                pass
            exit_code = 124
            break

        remaining_s = wall_limit_s - elapsed
        if rc is None and remaining_s >= 0.05 and (now - last_rss_sample) >= 0.10:
            last_rss_sample = now
            rss_b, _alive = pgrp_rss_and_alive(child_pgid, timeout_s=min(1.0, remaining_s))
            if rss_b > peak_rss_bytes:
                peak_rss_bytes = rss_b
            if rss_b > mem_limit_bytes:
                breach_kind = "memory"
                breach_obs = f"{rss_b / (1024.0 ** 3):.3f}"
                breach_thr = f"{mem_limit_gib:g}"
                breach_unit = "GiB"
                kill_owned_pgrp(child_pgid, proc, grace_s=0.35)
                try:
                    proc.wait(timeout=0.5)
                except Exception:
                    pass
                exit_code = 137
                break

        if rc is not None:
            exit_code = rc if rc >= 0 else (128 - rc)
            # Reap any lingering background children still belonging to child_pgid.
            rss_b, alive = pgrp_rss_and_alive(child_pgid)
            if rss_b > peak_rss_bytes:
                peak_rss_bytes = rss_b
            if alive:
                kill_owned_pgrp(child_pgid, proc, grace_s=0.35)
            # Detect RLIMIT_AS-induced allocation failure on Linux if rss sampler saw high usage.
            if sys.platform.startswith("linux") and exit_code != 0 and not breach_kind:
                ru = resource.getrusage(resource.RUSAGE_CHILDREN)
                ru_bytes = ru.ru_maxrss * 1024
                if ru_bytes > peak_rss_bytes:
                    peak_rss_bytes = ru_bytes
                if ru_bytes > mem_limit_bytes:
                    breach_kind = "memory"
                    breach_obs = f"{ru_bytes / (1024.0 ** 3):.3f}"
                    breach_thr = f"{mem_limit_gib:g}"
                    breach_unit = "GiB"
            break

        time.sleep(min(0.05, max(0.005, wall_limit_s - (time.monotonic() - t0))))

    # Fold child rusage maxrss for short-lived commands.
    ru = resource.getrusage(resource.RUSAGE_CHILDREN)
    ru_bytes = ru.ru_maxrss if sys.platform == "darwin" else ru.ru_maxrss * 1024
    if ru_bytes > peak_rss_bytes:
        peak_rss_bytes = ru_bytes

wall_s = time.monotonic() - t0
wall_ms = int(round(wall_s * 1000.0))
peak_rss_mib = peak_rss_bytes / (1024.0 * 1024.0)

with open(res_file, "w", encoding="utf-8") as fh:
    fh.write(f"EXIT={exit_code}\n")
    fh.write(f"WALL_S={wall_s:.3f}\n")
    fh.write(f"WALL_MS={wall_ms}\n")
    fh.write(f"PEAK_RSS_MIB={peak_rss_mib:.3f}\n")
    fh.write(f"PEAK_RSS_BYTES={peak_rss_bytes}\n")
    core_seconds = max(0.0, children_cpu_seconds() - sampling_cpu)
    fh.write(f"CORE_US={int(round(core_seconds * 1000000))}\n")
    fh.write(f"CANCELLED={int(bool(signal_received) or os.getppid() != orig_ppid or not pid_alive(caller_pid))}\n")
    fh.write(f"BREACH_KIND={breach_kind}\n")
    fh.write(f"BREACH_OBS={breach_obs}\n")
    fh.write(f"BREACH_THR={breach_thr}\n")
    fh.write(f"BREACH_UNIT={breach_unit}\n")

sys.exit(exit_code)
# END FROB PROCESS SUPERVISOR
