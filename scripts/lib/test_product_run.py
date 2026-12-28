#!/usr/bin/env python3
"""Run every test of the product test binaries that one `cargo test --no-run` built (RC2-07).

Input is the JSON message stream of `cargo test --no-run --message-format=json…`. Each libtest
binary is asked for its tests (`--list --format terse`, and with `--ignored` for the ignored ones),
then every test that is not ignored runs as its own process (`<binary> --exact <test>`), at most
`--jobs` at a time, with RUST_TEST_THREADS=1 and the environment cargo would give it: cwd = the
package root, CARGO_MANIFEST_DIR, CARGO_PKG_*, the `[env]` table of `.cargo/config.toml`, and
RUSTUP_TOOLCHAIN from `rust-toolchain.toml`. A target with `harness = false` in its Cargo.toml runs
once with no arguments and passes when it exits 0, as under cargo.

One process per test: a binary of many slow tests spreads over the job slots, the timeout applies
per test, and a hung or killed test is reported by name.

Every test ends in one class: `passed`, `failed` (FAILED, or a nonzero exit), or `not-run` (timed
out, killed by a signal, exited without a result line, ran nothing). A binary is `failed` when any
of its tests failed, else `not-run` when it was skipped, could not list its tests, listed no
runnable tests (empty or all ignored), or any planned test was not run or lacked an outcome, else
`passed`. Nothing that did not run is counted as passed or executed; a selection that executes zero
tests fails the run.

The known list (`scripts/test_product.known`) has four kinds of line:
  known <package>/<target> <test name> <bead id> <reason…>   a failure that is tracked elsewhere
  skip  <package>/<target> <reason…>                         a binary this runner does not start
  rows  <package>/<target> <reason…>                         a tier program started with --entries-only: its rows
                                                             run, its controls do not
  alone <package>/<target> <test name> <reason…>             a test started one at a time after all others finish
A known failure that passes, or a known/alone entry that the binary no longer lists, fails the run,
so the list cannot go stale.

Exit status: 0 when nothing failed or was not run except what the known list names;
1 otherwise; 2 on bad input.
"""
from __future__ import annotations

import argparse
import errno
import json
import math
import os
import re
import signal
import stat
import subprocess
import sys
import tempfile
import time
import tomllib
from concurrent.futures import ThreadPoolExecutor
from dataclasses import dataclass, field, replace
from functools import partial
from pathlib import Path

RESULT_RE = re.compile(
    r"^test result: (ok|FAILED)\. (\d+) passed; (\d+) failed; (\d+) ignored; (\d+) measured; (\d+) filtered out"
)
HEADER_RE = re.compile(r"^test (\S+?)(?: - should panic)? \.\.\. ")
FAILED_RE = re.compile(r"^test (\S+?)(?: - should panic)? \.\.\. FAILED$")
SECTION_RE = re.compile(r"^---- (\S+) std(?:out|err) ----$")
SUMMARY_FAIL_RE = re.compile(r"^    (\S+)$")
# Pinned Rust libtest `--list --format terse` grammar (`console.rs` + `formatters/terse.rs`):
# every line is `<non-whitespace-name>: test` or `<non-whitespace-name>: benchmark`, with no blank lines.
LIST_LINE_RE = re.compile(r"\A(\S+): (test|benchmark)\Z")
LIB_KINDS = frozenset({"lib", "proc-macro", "rlib", "cdylib", "dylib", "staticlib"})
LIST_TIMEOUT_S = 300.0
_STOP_POLL_S = 0.05
_REAP_TIMEOUT_S = 60.0
_REAP_RETRY_S = 1.0

# Each child runs in its own process group (pgid == proc.pid), so a signal to the runner
# does not reach it directly. The signal handler only latches the first signal via a single
# dict.setdefault without locking, waiting, or signaling another process; the thread owning each
# Popen observes cancellation, kills its group only while still unreaped, and reaps before return.
_STOP: dict[str, int] = {}


def _stop(signum: int, _frame) -> None:
    _STOP.setdefault("signal", signum)


def _stop_signal() -> int | None:
    return _STOP.get("signal")


def _kill_group(pgid: int) -> None:
    """SIGKILL a test's process group. macOS refuses killpg with EPERM when the group holds a
    process it cannot signal (a zombie among them); then the leader alone is killed."""
    try:
        os.killpg(pgid, signal.SIGKILL)
    except ProcessLookupError:
        pass
    except PermissionError:
        try:
            os.kill(pgid, signal.SIGKILL)
        except (ProcessLookupError, PermissionError):
            pass


@dataclass
class _ProcResult:
    returncode: int | None
    stopped_by: int | None = None
    timed_out: bool = False
    start_error: OSError | None = None
    started: bool = False


def _terminate_and_reap(proc: subprocess.Popen) -> int | None:
    """SIGKILL proc's process group only while proc is still unreaped, then reap it."""
    if proc.returncode is not None:
        return proc.returncode
    # SAFETY: setsid or setpgid made proc a group leader (pgid == proc.pid) and it has not been
    # reaped yet (proc.returncode is None), so POSIX guarantees proc.pid cannot have been recycled
    # for an unrelated process or process group.
    _kill_group(proc.pid)
    reap_deadline = time.monotonic() + _REAP_TIMEOUT_S
    while True:
        remaining = reap_deadline - time.monotonic()
        if remaining <= 0:
            return proc.poll()
        try:
            return proc.wait(timeout=min(remaining, _REAP_RETRY_S))
        except subprocess.TimeoutExpired:
            if proc.returncode is not None:
                return proc.returncode
            _kill_group(proc.pid)


# A preexec_fn can deadlock after fork in the worker pool. Start a fresh interpreter
# in an isolated group in the guard's session. Only exec the test after publishing
# that group to the same append-only tree read by envelope_guard.py. The error fd
# closes on exec, so a failed exec is still a start_error, never a test exit 126.
_REGISTER_AND_EXEC = r"""
import errno, os, signal, stat, sys
report, parent, session = map(int, sys.argv[1:4])
try:
    os.set_inheritable(report, False)
    pid = os.getpid()
    if os.getppid() != parent or os.getpgrp() != pid or os.getsid(0) != session:
        raise OSError(errno.ESRCH, "lost envelope owner before registration")
    fd = os.open(os.environ["FROB_ENVELOPE_TREE"],
                 os.O_WRONLY | os.O_CREAT | os.O_APPEND | os.O_NOFOLLOW | os.O_NONBLOCK, 0o600)
    try:
        info = os.fstat(fd)
        if not stat.S_ISREG(info.st_mode) or info.st_nlink != 1:
            raise OSError(errno.EINVAL, "expected a single regular envelope tree")
        line = f"{pid} {os.environ['FROB_ENVELOPE_ANCESTORS']}\n".encode("ascii")
        if os.write(fd, line) != len(line):
            raise OSError(errno.EIO, "short envelope group registration")
    finally:
        os.close(fd)
    if os.getppid() != parent:
        raise OSError(errno.ESRCH, "lost envelope owner before exec")
    for name in ("SIGPIPE", "SIGXFZ", "SIGXFSZ"):
        if hasattr(signal, name):
            signal.signal(getattr(signal, name), signal.SIG_DFL)
    if os.write(report, b"+") != 1:
        raise OSError(errno.EIO, "short envelope launch marker write")
    os.execvp(sys.argv[4], sys.argv[4:])
except OSError as exc:
    try:
        os.write(report, f"{exc.errno or errno.EIO}:{exc.strerror}".encode()[:512])
    except OSError:
        pass
    sys.exit(126)
"""


def _load_darwin_pidinfo():
    if sys.platform != "darwin":
        return None
    try:
        import ctypes as ct
        libc = ct.CDLL(None)
        pidinfo = libc.proc_pidinfo
        pidinfo.argtypes = [ct.c_int, ct.c_int, ct.c_uint64, ct.c_void_p, ct.c_int]
        pidinfo.restype = ct.c_int
        return ct, pidinfo
    except (AttributeError, ImportError, OSError):
        return None


_DARWIN_PIDINFO = _load_darwin_pidinfo()


def _live_ppid(pid: int) -> int | None:
    """Return the parent PID of live non-zombie session leader `pid`, or None if unavailable."""
    if pid == os.getpid():
        return os.getppid()
    if sys.platform.startswith("linux"):
        try:
            text = Path(f"/proc/{pid}/stat").read_text(encoding="ascii", errors="ignore")
            fields = text[text.rindex(")") + 2:].split()
            if len(fields) >= 4 and fields[0] not in ("Z", "X", "x") and int(fields[3]) == pid:
                return int(fields[1])
        except (OSError, ValueError):
            return None
        return None
    if _DARWIN_PIDINFO is not None:
        ct, pidinfo = _DARWIN_PIDINFO
        buf = (ct.c_uint32 * 16)()
        # PROC_PIDT_SHORTBSDINFO (13): [0]=pid, [1]=ppid, [3]=status (SZOMB=5), [8]=flags (INEXIT=4)
        if pidinfo(pid, 13, 0, buf, ct.sizeof(buf)) >= 36 and buf[0] == pid and buf[3] != 5 and (buf[8] & 4) == 0:
            return int(buf[1])
    return None


def _spawn_group(cmd: list[str], env: dict[str, str], **kwargs) -> tuple[subprocess.Popen, int | None]:
    keys = ("FROB_ENVELOPE_TREE", "FROB_ENVELOPE_ANCESTORS", "FROB_ENVELOPE_OUTER_SID")
    if not any(k in env or k in os.environ for k in keys):
        return subprocess.Popen(cmd, env=env, start_new_session=True, **kwargs), None

    tree, chain, outer = (env.get(k, "") for k in keys)
    # OUTER_SID belongs to the first guard, before setsid() in its primary child.
    # The session to preserve for accounting is the runner's, *not* the guard's.
    session = os.getsid(0)
    if (not os.path.isabs(tree) or not re.fullmatch(r"[0-9]+:[0-9]+(?:,[0-9]+:[0-9]+)*", chain)
            or not re.fullmatch(r"[1-9][0-9]{0,9}", outer) or outer == str(session)
            or any(k in os.environ and env.get(k) != os.environ[k] for k in keys)):
        raise OSError("invalid envelope registration context")
    root = chain.split(":", 1)[0]
    if (len(root) > 10 or not 1 < int(root) < 2**31
            or os.getsid(int(root)) != int(outer)
            or _live_ppid(session) != int(root)):
        raise OSError("invalid envelope owner")

    errors, report = os.pipe()
    try:
        os.set_blocking(errors, False)
        proc = subprocess.Popen(
            [sys.executable, "-I", "-S", "-B", "-c", _REGISTER_AND_EXEC,
             str(report), str(os.getpid()), str(session), *cmd],
            env=env, process_group=0, pass_fds=(report,), **kwargs,
        )
    except BaseException:
        os.close(errors)
        raise
    finally:
        os.close(report)
    return proc, errors


def _read_spawn_error(errors: int | None, prog: str) -> tuple[bool, OSError | None]:
    """Decode _REGISTER_AND_EXEC's non-blocking report pipe into `(launched, start_error)`.

    In standalone mode (`errors is None`), Popen's own exec-pipe already proved exec succeeded.
    Under outer envelope registration, `_REGISTER_AND_EXEC` writes a single pre-exec `b"+"`
    byte only after registering its PGID and immediately before `os.execvp`; any trailing
    `<errno>:<strerror>` bytes report registration or `os.execvp` failure, and an empty pipe
    means the bootstrap process died before reaching `os.execvp`.
    """
    if errors is None:
        return True, None
    # Never wait for EOF from an unrelated concurrent fork.
    chunks: list[bytes] = []
    total = 0
    while total < 1024:
        try:
            chunk = os.read(errors, 1024 - total)
        except BlockingIOError:
            break
        if not chunk:
            break
        chunks.append(chunk)
        total += len(chunk)
    detail = b"".join(chunks)
    if not detail:
        return False, None
    if detail.startswith(b"+"):
        detail = detail[1:]
        if not detail:
            return True, None
    number, _, reason = detail.partition(b":")
    try:
        err_no = int(number)
    except ValueError:
        err_no = errno.EIO
    return False, OSError(err_no, reason.decode(errors="replace"), prog)


def _run_process(
    cmd: list[str],
    *,
    cwd: str,
    env: dict[str, str],
    stdout,
    stderr,
    timeout: float,
) -> _ProcResult:
    """Run one isolated group, observing _STOP before spawn and throughout wait."""
    sig = _stop_signal()
    if sig is not None:
        return _ProcResult(returncode=None, stopped_by=sig, started=False)
    try:
        proc, errors = _spawn_group(
            cmd,
            cwd=cwd,
            env=env,
            stdin=subprocess.DEVNULL,
            stdout=stdout,
            stderr=stderr,
        )
    except OSError as e:
        return _ProcResult(returncode=None, start_error=e, started=False)

    deadline = time.monotonic() + timeout
    try:
        while True:
            sig = _stop_signal()
            if sig is not None:
                rc = _terminate_and_reap(proc)
                launched, _ = _read_spawn_error(errors, cmd[0])
                return _ProcResult(returncode=rc, stopped_by=sig, started=launched)
            remaining = deadline - time.monotonic()
            if remaining <= 0:
                _terminate_and_reap(proc)
                launched, spawn_err = _read_spawn_error(errors, cmd[0])
                if spawn_err is not None:
                    return _ProcResult(returncode=None, start_error=spawn_err, started=False)
                return _ProcResult(returncode=None, timed_out=True, started=launched)
            try:
                rc = proc.wait(timeout=min(remaining, _STOP_POLL_S))
                launched, spawn_err = _read_spawn_error(errors, cmd[0])
                if spawn_err is not None:
                    return _ProcResult(returncode=None, start_error=spawn_err, started=False)
                if not launched and rc >= 0:
                    return _ProcResult(
                        returncode=None,
                        start_error=OSError(errno.EIO, f"bootstrap exited {rc} before exec", cmd[0]),
                        started=False,
                    )
                signum = _stop_signal()
                if signum is not None and rc == -signum:
                    return _ProcResult(returncode=rc, stopped_by=signum, started=launched)
                return _ProcResult(returncode=rc, started=launched)
            except subprocess.TimeoutExpired:
                continue
    except BaseException:
        if proc.returncode is None:
            _terminate_and_reap(proc)
        raise
    finally:
        if errors is not None:
            os.close(errors)


@dataclass
class Binary:
    package: str
    version: str
    target: str
    kind: str
    executable: str
    manifest_dir: str
    harness: bool = True
    args: tuple[str, ...] = ()  # for a harness = false program

    @property
    def key(self) -> str:
        if self.kind in LIB_KINDS:
            return f"{self.package}/lib"
        if self.kind == "test":
            return f"{self.package}/test:lib" if self.target == "lib" else f"{self.package}/{self.target}"
        return f"{self.package}/{self.kind}:{self.target}"


@dataclass
class Plan:
    """What one binary will run: its tests (`[""]` for a harness = false program)."""

    binary: Binary
    tests: list[str] = field(default_factory=list)
    ignored: list[str] = field(default_factory=list)
    reason: str = ""  # set when the binary runs nothing: skipped, or its tests could not be listed
    benchmarks: int = 0
    killed_signal: int | None = None


@dataclass
class TestOutcome:
    binary: Binary
    test: str  # "" for a harness = false program
    status: str  # passed | failed | not-run
    reason: str = ""
    panic: str = ""
    seconds: float = 0.0
    log: str = ""
    known_matchable: bool = False  # True only on positive evidence that `test` itself failed
    executed: bool = False  # True only when the test actually launched and attempted execution
    killed_signal: int | None = None


def parse_package_id(pid: str) -> tuple[str, str]:
    """Name and version from either package-id form cargo has used."""
    if "#" in pid:  # path+file:///…/frob-core#0.0.1  or  …#frob-core@0.0.1
        frag = pid.rsplit("#", 1)[1]
        if "@" in frag:
            name, version = frag.split("@", 1)
            return name, version
        name = pid.rsplit("#", 1)[0].rstrip("/").rsplit("/", 1)[-1]
        return name, frag
    parts = pid.split(" ")  # frob-core 0.0.1 (path+file:///…)
    return parts[0], parts[1] if len(parts) > 1 else ""


def uses_harness(manifest_dir: str, kind: str, target: str) -> bool:
    """False when the target's Cargo.toml section says `harness = false`."""
    try:
        data = tomllib.loads((Path(manifest_dir) / "Cargo.toml").read_text())
    except (OSError, tomllib.TOMLDecodeError):
        return True
    if kind in LIB_KINDS:
        return data.get("lib", {}).get("harness", True) is not False
    for section in data.get(kind, []) if isinstance(data.get(kind), list) else []:
        if section.get("name") == target:
            return section.get("harness", True) is not False
    return True


def read_artifacts(stream) -> list[Binary]:
    """Test executables of one complete, successful build; ValueError for anything less."""
    found: dict[str, Binary] = {}
    finished: list[bool] = []
    for n, line in enumerate(stream, 1):
        line = line.strip()
        if not line.startswith("{"):
            continue
        try:
            msg = json.loads(line)
        except json.JSONDecodeError as e:
            raise ValueError(f"build output line {n} is not complete JSON ({e.msg}); is the capture truncated?") from e
        if msg.get("reason") == "build-finished":
            finished.append(msg.get("success") is True)
            continue
        if msg.get("reason") != "compiler-artifact" or not msg.get("executable"):
            continue
        if not msg.get("profile", {}).get("test"):
            continue
        try:
            name, version = parse_package_id(msg["package_id"])
            tgt = msg["target"]
            kind = tgt["kind"][0] if tgt.get("kind") else "test"
            manifest_dir = str(Path(msg["manifest_path"]).parent)
            b = Binary(name, version, tgt["name"], kind, msg["executable"], manifest_dir,
                       uses_harness(manifest_dir, kind, tgt["name"]))
        except (KeyError, TypeError, IndexError) as e:
            raise ValueError(f"build output line {n} has malformed compiler-artifact fields") from e
        prev = found.get(b.executable)
        if prev is not None and prev != b:
            raise ValueError(
                f"duplicate test executable {b.executable} for distinct targets {prev.key} and {b.key}"
                if prev.key != b.key
                else f"duplicate test executable {b.executable} for distinct identities of {b.key}"
            )
        found[b.executable] = b
    if finished != [True]:
        state = ("has no build-finished message" if not finished else
                 f"has {len(finished)} build-finished messages" if len(finished) > 1 else "reports a failed build")
        raise ValueError(f"the build output {state}; only one complete, successful build is accepted")
    binaries = sorted(found.values(), key=lambda b: (b.package, b.kind not in LIB_KINDS, b.kind, b.target))
    seen_keys: dict[str, Binary] = {}
    for b in binaries:
        prev = seen_keys.get(b.key)
        if prev is not None:
            raise ValueError(
                f"duplicate test binary key {b.key}: {prev.executable} and {b.executable}"
            )
        seen_keys[b.key] = b
    return binaries


def _is_devnull(path: Path) -> bool:
    try:
        return os.path.samefile(path, os.devnull)
    except OSError:
        return False


def _paths_conflict(out_path: Path, in_path: Path) -> bool:
    """True when out_path and in_path name or resolve to the same filesystem entry."""
    try:
        if os.path.samefile(out_path, in_path):
            return True
    except OSError:
        pass
    out_real = os.path.normcase(os.path.realpath(out_path))
    in_real = os.path.normcase(os.path.realpath(in_path))
    if out_real == in_real:
        return True
    out_parent_real = os.path.normcase(str(Path(os.path.realpath(out_path.parent)) / out_path.name))
    in_parent_real = os.path.normcase(str(Path(os.path.realpath(in_path.parent)) / in_path.name))
    return out_parent_real in (in_real, in_parent_real) or in_parent_real == out_real


def _is_darwin_root_link(path: Path) -> bool:
    return sys.platform == "darwin" and path in (Path("/tmp"), Path("/var"), Path("/etc"))


def _check_no_symlink_components(path: Path, label: str) -> None:
    """Refuse symlinks at any component along path (allowing only macOS root /tmp, /var, /etc)."""
    raw_parts = path.parts
    if not raw_parts:
        return
    if path.is_absolute():
        cur = Path(raw_parts[0])
        rest = raw_parts[1:]
    else:
        cur = Path(".")
        rest = raw_parts
    for idx, part in enumerate(rest):
        if part in ("", "."):
            continue
        cur = cur / part
        if _is_darwin_root_link(cur):
            continue
        try:
            st = os.lstat(cur)
        except FileNotFoundError:
            if ".." in rest[idx + 1:]:
                raise ValueError(f"{label} ({path}) traverses '..' past missing component ({cur})") from None
            return
        except OSError as e:
            raise ValueError(f"cannot inspect {label} ({path}): {e}") from e
        if stat.S_ISLNK(st.st_mode):
            raise ValueError(f"{label} ({path}) must not traverse symlink ({cur})")


def _check_output_dir(path: Path, label: str) -> None:
    """Refuse symlinks (including intermediate components) and non-directory paths for an output directory."""
    _check_no_symlink_components(path, label)
    try:
        st = os.lstat(path)
    except FileNotFoundError:
        return
    except OSError as e:
        raise ValueError(f"cannot inspect {label} ({path}): {e}") from e
    if stat.S_ISLNK(st.st_mode):
        raise ValueError(f"{label} ({path}) must not be a symlink")
    if not stat.S_ISDIR(st.st_mode):
        raise ValueError(f"{label} ({path}) exists and is not a directory")


def _check_output_target(
    path: Path,
    label: str,
    inputs: list[tuple[str, Path | None]],
) -> None:
    """Refuse conflicting paths, symlinks (including intermediate), and non-regular output targets before any write."""
    for in_label, in_path in inputs:
        if in_path is not None and _paths_conflict(path, in_path):
            raise ValueError(f"{label} ({path}) conflicts with {in_label} ({in_path})")
    _check_no_symlink_components(path, label)
    parent = path.parent
    if parent != Path(".") and not _is_darwin_root_link(parent):
        _check_output_dir(parent, f"{label} directory")
    try:
        st = os.lstat(path)
    except FileNotFoundError:
        return
    except OSError as e:
        raise ValueError(f"cannot inspect {label} ({path}): {e}") from e
    if stat.S_ISLNK(st.st_mode):
        raise ValueError(f"{label} ({path}) must not be a symlink")
    if not stat.S_ISREG(st.st_mode):
        raise ValueError(f"{label} ({path}) must be a regular file")
    if st.st_nlink != 1:
        raise ValueError(f"{label} ({path}) must not have other hard links")


def _validate_readable_file(path: Path, label: str, *, allow_devnull: bool = True) -> None:
    """Require an existing readable regular file (or /dev/null when allowed)."""
    st = os.stat(path)
    if not stat.S_ISREG(st.st_mode) and not (allow_devnull and _is_devnull(path)):
        allowed = f"a regular file or {os.devnull}" if allow_devnull else "a regular file"
        raise ValueError(f"{label} ({path}) must be {allowed}")
    with open(path, encoding="utf-8"):
        pass


def incomplete_summary(reason: str) -> dict[str, object]:
    """Valid frob.test-product/1 summary for a run that did not finish cleanly."""
    return {
        "schema": "frob.test-product/1",
        "binaries_built": 0,
        "binaries_run": 0,
        "passed": 0,
        "failed": 0,
        "not_run": 0,
        "skipped": [],
        "alone": [],
        "rows_only": [],
        "tests_passed": 0,
        "tests_failed": 0,
        "tests_not_run": 0,
        "tests_ignored": 0,
        "unexpected": [reason],
        "known_still_failing": [],
        "known_now_passing": [],
        "wall_seconds": 0.0,
    }


def _output_fd(path: str, flags: int, *, protected: frozenset[tuple[int, int]] = frozenset()) -> int:
    """Check the opened object before truncating it, including on a final rewrite."""
    fd = os.open(path, (flags & ~os.O_TRUNC) | os.O_NOFOLLOW | os.O_NONBLOCK, 0o600)
    try:
        info = os.fstat(fd)
        if not stat.S_ISREG(info.st_mode) or info.st_nlink != 1:
            raise OSError(f"output ({path}) must be a regular file with no other links")
        if (info.st_dev, info.st_ino) in protected:
            raise OSError(f"output ({path}) would overwrite an input or the summary")
        os.ftruncate(fd, 0)
        return fd
    except BaseException:
        os.close(fd)
        raise


def _write_summary(
    path: Path,
    payload: dict[str, object],
    *,
    protected: frozenset[tuple[int, int]] = frozenset(),
    stop_unexpected: list[str] | None = None,
    on_stop=None,
) -> int | None:
    """Write summary JSON safely via _output_fd; when stop_unexpected or on_stop is given, fold any
    already-latched stop signal into payload before writing so no transient green summary hits disk."""
    recorded: int | None = None
    with open(path, "w", encoding="utf-8", opener=partial(_output_fd, protected=protected)) as out:
        if stop_unexpected is not None or on_stop is not None:
            stop_signum = _stop_signal()
            if stop_signum is not None:
                recorded = stop_signum
                if on_stop is not None:
                    on_stop(stop_signum)
                elif stop_unexpected is not None:
                    stop_unexpected.append(f"RUN STOPPED BY SIGNAL {stop_signum}")
        data = json.dumps(payload, indent=1) + "\n"
        out.write(data)
    return recorded


def _capture_stream(out_path_str: str, protected_strs: list[str]) -> int:
    """Stream stdin into out_path via _output_fd so late link/type swaps fail closed."""
    out_path = Path(out_path_str)
    protected_paths = [Path(p) for p in protected_strs if p]
    protected_inodes: set[tuple[int, int]] = set()
    for p in protected_paths:
        if _paths_conflict(out_path, p):
            print(f"test_product: build artifacts ({out_path}) conflicts with {p}", file=sys.stderr)
            return 2
        try:
            st = os.stat(p)
        except OSError as e:
            print(f"test_product: cannot inspect protected path ({p}): {e}", file=sys.stderr)
            return 2
        protected_inodes.add((st.st_dev, st.st_ino))
    protected = frozenset(protected_inodes)
    in_fd = sys.stdin.fileno()
    try:
        first = os.read(in_fd, 65536)
        parent = out_path.parent
        if parent != Path(".") and not (sys.platform == "darwin" and parent in (Path("/tmp"), Path("/var"))):
            _check_output_dir(parent, "build artifacts directory")
        with open(out_path, "wb", opener=partial(_output_fd, protected=protected)) as out:
            if first:
                out.write(first)
                while True:
                    chunk = os.read(in_fd, 65536)
                    if not chunk:
                        break
                    out.write(chunk)
    except (OSError, ValueError) as e:
        print(f"test_product: {e}", file=sys.stderr)
        return 2
    return 0


def _invalidate_existing_summary(
    summary_path: Path,
    protected_paths: list[tuple[str, Path | None]],
    reason: str,
) -> None:
    """Overwrite an already-existing regular summary only when it cannot alias any other path."""
    try:
        os.lstat(summary_path)
    except OSError:
        return
    try:
        _check_output_target(summary_path, "--summary", protected_paths)
        _write_summary(summary_path, incomplete_summary(reason))
    except (OSError, ValueError):
        return


_CLI_FLAGS = frozenset({
    "--artifacts", "--root", "--known", "--jobs", "--timeout", "--log-dir", "--summary", "-h", "--help",
})


def _is_cli_flag(tok: str) -> bool:
    return tok in ("-h", "--help") or tok.startswith("--")


def _invalidate_on_parse_error(
    raw_argv: list[str],
    *,
    default_log_dir: str | None = None,
    reason: str = "RUN INCOMPLETE: invalid runner arguments",
) -> None:
    """Invalidate pre-existing summaries on CLI parse errors without creating or clobbering files."""
    if "-h" in raw_argv or "--help" in raw_argv:
        return
    summary_vals: list[tuple[int, str]] = []
    log_dir_supplied = False
    log_dir_cands: list[str] = []
    flag_indices: set[int] = set()
    i = 0
    while i < len(raw_argv):
        tok = raw_argv[i]
        if tok == "--summary":
            flag_indices.add(i)
            if i + 1 < len(raw_argv) and not _is_cli_flag(raw_argv[i + 1]):
                summary_vals.append((i + 1, raw_argv[i + 1]))
                i += 2
                continue
            i += 1
            continue
        if tok.startswith("--summary="):
            summary_vals.append((i, tok.split("=", 1)[1]))
            i += 1
            continue
        if tok == "--log-dir":
            flag_indices.add(i)
            if i + 1 < len(raw_argv) and not _is_cli_flag(raw_argv[i + 1]):
                log_dir_supplied = True
                log_dir_cands.append(raw_argv[i + 1])
                i += 2
                continue
            i += 1
            continue
        if tok.startswith("--log-dir="):
            log_dir_supplied = True
            log_dir_cands.append(tok.split("=", 1)[1])
            i += 1
            continue
        i += 1

    targets: list[Path] = []
    if default_log_dir is None:
        for _idx, val in summary_vals:
            if not val:
                continue
            sp = Path(val)
            if any(
                Path(ld).is_symlink() and (sp == Path(ld) or Path(ld) in sp.parents)
                for ld in log_dir_cands if ld
            ):
                continue
            targets.append(sp)
    else:
        cand_dirs = log_dir_cands if log_dir_supplied else ([default_log_dir] if default_log_dir else [])
        for cand_raw in cand_dirs:
            if not cand_raw:
                continue
            cand_dir = Path(cand_raw)
            try:
                _check_output_dir(cand_dir, "--log-dir")
                st = os.lstat(cand_dir)
            except (OSError, ValueError):
                continue
            if not stat.S_ISDIR(st.st_mode):
                continue
            targets.append(cand_dir / "summary.json")

    for summary_path in targets:
        skip_indices = set(flag_indices)
        for idx, val in summary_vals:
            if val and not Path(val).is_symlink() and _paths_conflict(summary_path, Path(val)):
                skip_indices.add(idx)
        protected_paths: list[tuple[str, Path | None]] = []
        for idx, tok in enumerate(raw_argv):
            if idx in skip_indices or tok in _CLI_FLAGS:
                continue
            if tok.startswith("--") and "=" in tok:
                flag, val = tok.split("=", 1)
                if val:
                    protected_paths.append((flag, Path(val)))
            elif tok:
                protected_paths.append(("argument", Path(tok)))
        _invalidate_existing_summary(summary_path, protected_paths, reason)


def read_known(
    path: Path | None,
) -> tuple[dict[str, dict[str, str]], dict[str, str], dict[str, dict[str, str]], dict[str, str]]:
    """(known failures: key -> {test -> 'bead: reason'}, skips: key -> reason, alone: key -> {test -> reason},
    rows only: key -> reason)."""
    known: dict[str, dict[str, str]] = {}
    skips: dict[str, str] = {}
    alone: dict[str, dict[str, str]] = {}
    rows: dict[str, str] = {}
    if path is None:
        return known, skips, alone, rows
    _validate_readable_file(path, "--known", allow_devnull=True)
    for n, raw in enumerate(path.read_text(encoding="utf-8").splitlines(), 1):
        line = raw.strip()
        if not line or line.startswith("#"):
            continue
        parts = line.split()
        if parts[0] == "known" and len(parts) >= 5:
            known.setdefault(parts[1], {})[parts[2]] = f"{parts[3]}: {' '.join(parts[4:])}"
        elif parts[0] == "skip" and len(parts) >= 3:
            skips[parts[1]] = " ".join(parts[2:])
        elif parts[0] == "rows" and len(parts) >= 3:
            rows[parts[1]] = " ".join(parts[2:])
        elif parts[0] == "alone" and len(parts) >= 4:
            alone.setdefault(parts[1], {})[parts[2]] = " ".join(parts[3:])
        else:
            raise ValueError(
                f"{path}:{n}: expected `known KEY TEST BEAD REASON…`, `skip KEY REASON…`, `rows KEY REASON…`, "
                f"or `alone KEY TEST REASON…`"
            )
    return known, skips, alone, rows


def cargo_env(root: Path) -> dict[str, str]:
    """What cargo adds to every test process beyond the per-package variables."""
    env: dict[str, str] = {}
    cfg = root / ".cargo" / "config.toml"
    if cfg.exists():
        for k, v in tomllib.loads(cfg.read_text()).get("env", {}).items():
            env[k] = v["value"] if isinstance(v, dict) else str(v)
    tc = root / "rust-toolchain.toml"
    if tc.exists():
        channel = tomllib.loads(tc.read_text()).get("toolchain", {}).get("channel")
        if channel:
            env["RUSTUP_TOOLCHAIN"] = channel
    return env


def binary_env(b: Binary, base_env: dict[str, str]) -> dict[str, str]:
    env = dict(os.environ)
    env.update(base_env)
    major, minor, patch = (b.version.split("-")[0].split(".") + ["0", "0", "0"])[:3]
    env.update({
        "CARGO_MANIFEST_DIR": b.manifest_dir,
        "CARGO_PKG_NAME": b.package,
        "CARGO_PKG_VERSION": b.version,
        "CARGO_PKG_VERSION_MAJOR": major,
        "CARGO_PKG_VERSION_MINOR": minor,
        "CARGO_PKG_VERSION_PATCH": patch,
        "CARGO_CRATE_NAME": b.target.replace("-", "_"),
        "RUST_TEST_THREADS": "1",  # one core per job slot, whatever the caller exported
    })
    deps = str(Path(b.executable).parent)
    for var in ("DYLD_FALLBACK_LIBRARY_PATH", "LD_LIBRARY_PATH"):
        env[var] = deps + (os.pathsep + env[var] if env.get(var) else "")
    return env


@dataclass
class ParsedOutput:
    passed: int
    failed: int
    ignored: int
    saw_result: bool
    result_statuses: list[str]
    started_tests: list[str]
    failures: dict[str, str]


def _find_tail_failures_block(lines: list[str]) -> int | None:
    """Locate libtest's trailing `failures:` summary list before a `test result: FAILED.` line.

    A `failures:` line printed inside `---- <test> stdout ----` must not prematurely end the
    captured-stdout section and expose indented lines or spoofed `test result:` lines to the
    parser. Libtest's real trailing summary appears immediately before the final failing
    `test result:` line and contains only blank lines and `    <test_name>` entries.
    """
    for end in range(len(lines) - 1, -1, -1):
        m = RESULT_RE.match(lines[end])
        if not m or m.group(1) != "FAILED" or int(m.group(3)) < 1:
            continue
        i = end - 1
        while i >= 0 and not lines[i].strip():
            i -= 1
        saw_entry = False
        while i >= 0 and SUMMARY_FAIL_RE.match(lines[i]):
            saw_entry = True
            i -= 1
        if saw_entry and i >= 0 and lines[i] == "failures:":
            return i
    return None


def parse_libtest_output(text: str) -> ParsedOutput:
    """Parse libtest output, tracking test header lines and failures outside captured stdout sections."""
    lines = text.splitlines()
    tail_failures_idx = _find_tail_failures_block(lines)
    passed = failed = ignored = 0
    result_statuses: list[str] = []
    started_tests: list[str] = []
    failing: list[str] = []
    panics: dict[str, str] = {}
    panic_done: set[str] = set()
    section = None
    in_failures_list = False
    for idx, line in enumerate(lines):
        if line == "failures:" and (section is None or idx == tail_failures_idx):
            section = None
            in_failures_list = True
            continue
        m = SECTION_RE.match(line)
        if m and (section is None or not started_tests or m.group(1) in started_tests):
            section = m.group(1)
            in_failures_list = False
            continue
        if section is None:
            m = RESULT_RE.match(line)
            if m:
                in_failures_list = False
                result_statuses.append(m.group(1))
                passed += int(m.group(2))
                failed += int(m.group(3))
                ignored += int(m.group(4))
                continue
            if in_failures_list:
                m = SUMMARY_FAIL_RE.match(line)
                if m and m.group(1) not in failing:
                    failing.append(m.group(1))
                continue
            m = HEADER_RE.match(line)
            if m:
                started_tests.append(m.group(1))
                fm = FAILED_RE.match(line)
                if fm and fm.group(1) not in failing:
                    failing.append(fm.group(1))
                continue
        elif section not in panic_done:
            if section not in panics and "panicked at" in line:
                panics[section] = line.strip()
            elif panics.get(section, "").endswith(":") and line.strip():
                panics[section] += " " + line.strip()  # the message follows `panicked at file:line:col:`
                panic_done.add(section)
    return ParsedOutput(
        passed=passed,
        failed=failed,
        ignored=ignored,
        saw_result=bool(result_statuses),
        result_statuses=result_statuses,
        started_tests=started_tests,
        failures={t: panics.get(t, "") for t in failing},
    )


def parse_output(text: str) -> tuple[int, int, int, bool, dict[str, str]]:
    """(passed, failed, ignored, saw a result line, failing test -> first panic line)."""
    p = parse_libtest_output(text)
    return p.passed, p.failed, p.ignored, p.saw_result, p.failures


def _parse_list_entries(text: str) -> tuple[list[str], list[str]]:
    """Parse strict libtest `--list --format terse` output into `(tests, benchmarks)`.

    Pinned `libtest` (`TerseFormatter::write_test_discovered` + `list_tests_console`) emits only
    `<name>: test\\n` and `<name>: benchmark\\n` lines (or empty stdout when nothing is listed).
    Rejects malformed lines, blank lines, empty/whitespace names, CR noise, and duplicate entries.
    """
    if not text:
        return [], []
    if "\r" in text:
        raise ValueError("unexpected carriage return in --list --format terse output")
    body = text[:-1] if text.endswith("\n") else text
    tests: list[str] = []
    benchmarks: list[str] = []
    seen: set[str] = set()
    for n, line in enumerate(body.split("\n"), 1):
        m = LIST_LINE_RE.match(line)
        if not m:
            raise ValueError(f"malformed --list --format terse line {n}: {line!r}")
        name, kind = m.group(1), m.group(2)
        if any(ord(ch) < 0x20 or ord(ch) == 0x7F for ch in name):
            raise ValueError(f"control character in --list --format terse line {n}: {line!r}")
        if name in seen:
            raise ValueError(f"duplicate {kind} name in --list --format terse output: {name}")
        seen.add(name)
        if kind == "test":
            tests.append(name)
        else:
            benchmarks.append(name)
    return tests, benchmarks


def parse_list(text: str) -> list[str]:
    """Test names from strict `--list --format terse` output (benchmarks are validated, not counted)."""
    return _parse_list_entries(text)[0]


def plan_binary(b: Binary, base_env: dict[str, str]) -> Plan:
    sig = _stop_signal()
    if sig is not None:
        return Plan(b, reason=f"run stopped by signal {sig}")
    if not b.harness:
        return Plan(b, [""])
    env = binary_env(b, base_env)
    entries: list[tuple[list[str], list[str]]] = []
    for extra in ([], ["--ignored"]):
        label = "--list --ignored" if extra else "--list"
        with tempfile.TemporaryFile() as out_f, tempfile.TemporaryFile() as err_f:
            res = _run_process(
                [b.executable, "--list", "--format", "terse", *extra],
                cwd=b.manifest_dir,
                env=env,
                stdout=out_f,
                stderr=err_f,
                timeout=LIST_TIMEOUT_S,
            )
            if res.start_error is not None:
                return Plan(b, reason=f"could not start: {res.start_error}")
            if res.stopped_by is not None:
                return Plan(b, reason=f"run stopped by signal {res.stopped_by}")
            if res.timed_out:
                return Plan(b, reason=f"listing its tests timed out after {LIST_TIMEOUT_S:.0f} s")
            if res.returncode != 0:
                err_f.seek(0)
                stderr = err_f.read().decode("utf-8", errors="replace")
                last = (stderr.strip().splitlines() or [""])[-1]
                killed_sig = -res.returncode if res.returncode is not None and res.returncode < 0 else None
                return Plan(b, reason=f"listing its tests exited {res.returncode}: {last}", killed_signal=killed_sig)
            out_f.seek(0)
            stdout = out_f.read().decode("utf-8", errors="replace")
            try:
                entries.append(_parse_list_entries(stdout))
            except ValueError as e:
                return Plan(b, reason=f"invalid {label} output: {e}")
    (listed, listed_benchmarks), (ignored, ignored_benchmarks) = entries
    listed_set = set(listed)
    unknown_ignored = [t for t in ignored if t not in listed_set]
    if unknown_ignored:
        return Plan(
            b,
            reason=f"listing ignored tests named entries outside --list: {', '.join(unknown_ignored)}",
        )
    bench_set = set(listed_benchmarks)
    unknown_ignored_benches = [t for t in ignored_benchmarks if t not in bench_set]
    if unknown_ignored_benches:
        return Plan(
            b,
            reason=(
                "listing ignored benchmarks named entries outside --list: "
                + ", ".join(unknown_ignored_benches)
            ),
        )
    skip = set(ignored)
    return Plan(b, [t for t in listed if t not in skip], ignored, benchmarks=len(listed_benchmarks))


def run_test_guarded(b: Binary, test: str, base_env: dict[str, str], timeout: float,
                     log_dir: Path, *, protected: frozenset[tuple[int, int]] = frozenset()) -> TestOutcome:
    """run_test, with any runner error recorded as that test not run instead of ending the run."""
    try:
        return run_test(b, test, base_env, timeout, log_dir, protected)
    except Exception as e:  # noqa: BLE001 - one test's runner error must not lose every other result
        return TestOutcome(b, test, "not-run", f"runner error: {type(e).__name__}: {e}", executed=False)


def safe_name(s: str) -> str:
    return re.sub(r"[^A-Za-z0-9_.:-]", "_", s) or "main"


def _unique_log_component(raw: str, rendered: str, *, ambiguous: bool = False) -> str:
    """Keep simple ASCII names readable while guaranteeing collision-free, length-bounded filenames."""
    base = safe_name(rendered)
    needs_digest = ambiguous or (base != rendered) or len(base) > 180 or base in (".", "..")
    if not needs_digest:
        return base
    import hashlib

    digest = hashlib.sha256(raw.encode("utf-8", errors="surrogateescape")).hexdigest()[:12]
    return f"{base[:120]}__{digest}"


def run_test(b: Binary, test: str, base_env: dict[str, str], timeout: float, log_dir: Path,
             protected: frozenset[tuple[int, int]] = frozenset()) -> TestOutcome:
    key_parts = b.key.split("/")
    key_ambiguous = len(key_parts) != 2 or any("__" in p for p in key_parts)
    bin_dir = _unique_log_component(b.key, b.key.replace("/", "__"), ambiguous=key_ambiguous)
    test_stem = _unique_log_component(test, test) if test else "main"
    log = log_dir / bin_dir / (test_stem + ".log")
    sig = _stop_signal()
    if sig is not None:
        return TestOutcome(b, test, "not-run", f"run stopped by signal {sig}", log=str(log), executed=False)
    if log.parent.is_symlink():
        raise OSError(f"test log directory ({log.parent}) must not be a symlink")
    log.parent.mkdir(parents=True, exist_ok=True)
    if log.parent.is_symlink():
        raise OSError(f"test log directory ({log.parent}) must not be a symlink")
    cmd = [b.executable, *b.args] if test == "" else [b.executable, "--exact", test]
    env = binary_env(b, base_env)
    start = time.monotonic()
    with open(log, "wb", opener=partial(_output_fd, protected=protected)) as out:
        res = _run_process(
            cmd,
            cwd=b.manifest_dir,
            env=env,
            stdout=out,
            stderr=subprocess.STDOUT,
            timeout=timeout,
        )
    if res.start_error is not None:
        return TestOutcome(b, test, "not-run", f"could not start: {res.start_error}", log=str(log), executed=False)
    secs = time.monotonic() - start
    if res.stopped_by is not None:
        return TestOutcome(b, test, "not-run", f"run stopped by signal {res.stopped_by}",
                           seconds=secs, log=str(log), executed=res.started)
    rc = res.returncode
    reason = f"timed out after {timeout:.0f} s" if res.timed_out else ""
    text = log.read_text(errors="replace")
    o = TestOutcome(b, test, "passed", "", "", secs, str(log), executed=res.started)
    if rc is None:
        o.status, o.reason = "not-run", reason
        if parse_output(text)[3]:
            o.reason += " (its output has a result line: the tests ended, the process did not exit)"
    elif rc < 0:
        o.status, o.reason, o.killed_signal = "not-run", f"killed by signal {-rc}", -rc
    elif test == "":
        if rc != 0:
            o.status, o.reason = "failed", f"exited {rc}"
            o.panic = next((l.strip() for l in reversed(text.splitlines()) if l.strip()), "")
            o.known_matchable = True
    else:
        parsed = parse_libtest_output(text)
        if not parsed.saw_result:
            o.status, o.reason = "not-run", f"exited {rc} before printing a result line"
        elif parsed.passed == 0 and parsed.failed == 0 and not parsed.started_tests and not parsed.failures:
            o.status, o.reason, o.executed = "not-run", "ran no test", False
        elif parsed.failed or parsed.failures or "FAILED" in parsed.result_statuses:
            if test not in parsed.failures:
                reported = list(parsed.failures) or parsed.started_tests or ["<none>"]
                o.status = "not-run"
                o.reason = (
                    f"expected {test} to run, but output reported failure for {reported} "
                    f"(failed={parsed.failed}, passed={parsed.passed})"
                )
            elif (
                rc == 101
                and parsed.result_statuses == ["FAILED"]
                and parsed.failed == 1
                and parsed.passed == 0
                and parsed.started_tests == [test]
                and list(parsed.failures) == [test]
            ):
                o.status, o.panic, o.known_matchable = "failed", parsed.failures[test], True
            else:
                o.status, o.panic = "failed", parsed.failures[test]
                o.reason = (
                    f"unexpected --exact {test} failure evidence "
                    f"(rc={rc}, results={parsed.result_statuses}, passed={parsed.passed}, "
                    f"failed={parsed.failed}, started={parsed.started_tests}, "
                    f"failed_names={list(parsed.failures)})"
                )
        elif (
            parsed.result_statuses == ["ok"]
            and parsed.passed == 1
            and parsed.failed == 0
            and parsed.started_tests == [test]
        ):
            if rc != 0:
                o.status, o.reason = "failed", f"exited {rc} after its test passed"
        else:
            o.status = "not-run"
            o.reason = (
                f"did not positively confirm only {test} passed "
                f"(results={parsed.result_statuses}, passed={parsed.passed}, "
                f"started={parsed.started_tests})"
            )
    return o


def _empty_plan_reason(p: Plan) -> str:
    """Honest reason why a validly listed binary had zero runnable tests."""
    if p.ignored:
        n = len(p.ignored)
        return f"all {n} test{'s' if n != 1 else ''} ignored"
    if p.benchmarks:
        n = p.benchmarks
        return f"no tests ({n} benchmark{'s' if n != 1 else ''})"
    return "no tests"


def _failure_detail(o: TestOutcome) -> str:
    detail = o.panic or "(no panic line)"
    return f"{o.reason}: {detail}" if o.reason else detail


def _effective_reason(reason: str, killed_signal: int | None, stop_signum: int | None) -> str:
    if stop_signum is not None and killed_signal == stop_signum:
        return f"run stopped by signal {stop_signum}"
    return reason


def _report_unplanned_outcome(
    o: TestOutcome,
    label: str,
    unexpected: list[str],
    stop_signum: int | None = None,
) -> None:
    name = f"{o.binary.key} {o.test}" if o.test else o.binary.key
    unexpected.append(f"NOT RUN {name}: outcome reported for {label}")
    if o.status == "failed":
        unexpected.append(f"FAILED {name} ({label}): {_failure_detail(o)}")
    elif o.status == "not-run" and o.reason:
        reason = _effective_reason(o.reason, o.killed_signal, stop_signum)
        unexpected.append(f"NOT RUN {name} ({label}): {reason}")


def _evaluate_run(
    plans: list[Plan],
    outcomes: list[TestOutcome],
    known: dict[str, dict[str, str]],
    skips: dict[str, str],
    alone: dict[str, dict[str, str]],
    rows: dict[str, str],
    unexpected: list[str],
    recorded_sig: int | None,
) -> tuple[dict[str, str], list[str], list[str], list[str], list[TestOutcome], int]:
    """Normalize to one outcome per planned test; never count empty, missing, duplicate, or unplanned as passed."""
    by_key: dict[str, list[TestOutcome]] = {}
    for o in outcomes:
        by_key.setdefault(o.binary.key, []).append(o)
    planned_keys = {p.binary.key for p in plans}
    for extra_key in sorted(by_key.keys() - planned_keys):
        for o in by_key[extra_key]:
            _report_unplanned_outcome(o, "unplanned binary", unexpected, recorded_sig)

    status: dict[str, str] = {}
    not_run_empty: list[str] = []
    still_known: list[str] = []
    now_passing: list[str] = []
    normalized_outcomes: list[TestOutcome] = []
    not_executed_binaries = 0
    executed_planned_tests = 0

    for p in sorted(plans, key=lambda p: p.binary.key):
        k = p.binary.key
        raw_results = by_key.get(k, [])
        if p.reason:
            status[k] = "not-run"
            not_executed_binaries += 1
            if not p.reason.startswith("skipped"):
                reason = _effective_reason(p.reason, p.killed_signal, recorded_sig)
                unexpected.append(f"NOT RUN {k}: {reason}")
            else:
                if k in known:
                    unexpected.append(f"KNOWN LIST known names {k}, which is also skipped")
                if k in alone:
                    unexpected.append(f"KNOWN LIST alone names {k}, which is also skipped")
                if k in rows:
                    unexpected.append(f"KNOWN LIST rows names {k}, which is also skipped")
            for o in raw_results:
                _report_unplanned_outcome(o, "unrun binary", unexpected, recorded_sig)
            continue

        expected = known.get(k, {})
        if not p.tests:
            status[k] = "not-run"
            not_executed_binaries += 1
            not_run_empty.append(f"{k}: {_empty_plan_reason(p)}")
            for o in raw_results:
                _report_unplanned_outcome(o, "empty binary", unexpected, recorded_sig)
        else:
            by_test: dict[str, list[TestOutcome]] = {}
            for o in raw_results:
                by_test.setdefault(o.test, []).append(o)
            planned_set = set(p.tests)
            has_unplanned_test = False
            for extra_test in sorted(by_test.keys() - planned_set):
                has_unplanned_test = True
                for o in by_test[extra_test]:
                    _report_unplanned_outcome(o, "unplanned test", unexpected, recorded_sig)

            executed_here = 0
            plan_outcomes: list[TestOutcome] = []
            for test in p.tests:
                obs = by_test.get(test, [])
                if not obs:
                    plan_outcomes.append(
                        TestOutcome(p.binary, test, "not-run", "missing test outcome", executed=False)
                    )
                elif len(obs) == 1:
                    if obs[0].executed:
                        executed_here += 1
                    item = obs[0]
                    if item.status == "not-run":
                        eff = _effective_reason(item.reason, item.killed_signal, recorded_sig)
                        if eff != item.reason:
                            item = replace(item, reason=eff)
                    plan_outcomes.append(item)
                else:
                    any_executed = any(o.executed for o in obs)
                    if any_executed:
                        executed_here += 1
                    name = f"{k} {test}" if test else k
                    plan_outcomes.append(
                        TestOutcome(
                            p.binary, test, "not-run", f"duplicate outcomes ({len(obs)})",
                            executed=any_executed,
                        )
                    )
                    for o in obs:
                        if o.status == "failed":
                            unexpected.append(f"FAILED {name} (duplicate outcome): {_failure_detail(o)}")
                        elif o.status == "not-run" and o.reason:
                            reason = _effective_reason(o.reason, o.killed_signal, recorded_sig)
                            unexpected.append(f"NOT RUN {name} (duplicate outcome): {reason}")

            executed_planned_tests += executed_here
            if executed_here == 0:
                not_executed_binaries += 1
            normalized_outcomes.extend(plan_outcomes)
            status[k] = (
                "failed" if any(o.status == "failed" for o in plan_outcomes)
                else "not-run" if (has_unplanned_test or any(o.status == "not-run" for o in plan_outcomes))
                else "passed"
            )
            for o in plan_outcomes:
                name = f"{k} {o.test}" if o.test else k
                if o.status == "failed" and o.known_matchable and o.test in expected:
                    still_known.append(f"{name} ({expected[o.test]})")
                elif o.status == "failed":
                    unexpected.append(f"FAILED {name}: {_failure_detail(o)}")
                elif o.status == "not-run":
                    unexpected.append(f"NOT RUN {name}: {o.reason}")
                elif o.test in expected:
                    now_passing.append(f"{name} ({expected[o.test]})")

        for test in expected:
            if test not in p.tests:
                where = "marks it ignored" if test in p.ignored else "does not list it"
                unexpected.append(f"KNOWN LIST names {k} {test}, but the binary {where}")
        for test in alone.get(k, {}):
            if test not in p.tests:
                where = "marks it ignored" if test in p.ignored else "does not list it"
                unexpected.append(f"KNOWN LIST alone names {k} {test}, but the binary {where}")

    for key in known:
        if key not in status:
            unexpected.append(f"KNOWN LIST names {key}, which the build did not produce")
    for key in skips:
        if key not in status:
            unexpected.append(f"KNOWN LIST skip names {key}, which the build did not produce")
    for key in rows:
        if key not in status:
            unexpected.append(f"KNOWN LIST rows names {key}, which the build did not produce")
    for key in alone:
        if key not in status:
            unexpected.append(f"KNOWN LIST alone names {key}, which the build did not produce")

    if executed_planned_tests == 0 and recorded_sig is None:
        unexpected.append("NO TESTS RAN: selection executed zero tests")

    binaries_run = len(plans) - not_executed_binaries
    return status, not_run_empty, still_known, now_passing, normalized_outcomes, binaries_run


def _parse_nonempty_path(raw: str | None, label: str) -> Path | None:
    if raw is None:
        return None
    if not raw:
        raise ValueError(f"{label} must not be empty")
    return Path(raw)


def main(argv: list[str] | None = None, *, prepare: str | None = None) -> int:
    """The shell wrapper calls the same validation before its build or artifact reuse."""
    ap = argparse.ArgumentParser(description=__doc__.split("\n\n")[0], allow_abbrev=False)
    ap.add_argument("--artifacts", required=True, help="cargo --message-format=json output")
    ap.add_argument("--root", required=True, help="workspace root (for .cargo/config.toml)")
    ap.add_argument("--known", default=None)
    # Defer conversion until a previous summary is no longer visible as a pass.
    ap.add_argument("--jobs", default="8")
    ap.add_argument("--timeout", default="1800", help="seconds per test")
    ap.add_argument("--log-dir", action="append", required=True)
    ap.add_argument("--summary", action="append", default=None, help="write a JSON summary here")
    raw_argv = list(sys.argv[1:] if argv is None else argv)
    try:
        args = ap.parse_args(raw_argv)
    except SystemExit as exc:
        code = exc.code if isinstance(exc.code, int) else 2
        if code != 0:
            _invalidate_on_parse_error(raw_argv)
        return code

    _STOP.clear()
    for signum in (signal.SIGTERM, signal.SIGINT, signal.SIGHUP):
        signal.signal(signum, _stop)

    try:
        if len(args.log_dir) > 1 or (args.summary is not None and len(args.summary) > 1):
            _invalidate_on_parse_error(raw_argv)
            if args.summary is not None and len(args.summary) > 1:
                raise ValueError("--summary must not be repeated")
            raise ValueError("--log-dir must not be repeated")
        args.log_dir = args.log_dir[0]
        args.summary = args.summary[0] if args.summary is not None else None
        summary_path = _parse_nonempty_path(args.summary, "--summary")
        raw_log_dir = Path(args.log_dir) if args.log_dir else None
        if summary_path is not None:
            if raw_log_dir is not None and raw_log_dir.is_symlink() and (
                summary_path == raw_log_dir or raw_log_dir in summary_path.parents
            ):
                raise ValueError(f"--log-dir ({raw_log_dir}) must not be a symlink")
            _check_output_target(summary_path, "--summary", [
                ("--artifacts", Path(args.artifacts) if args.artifacts else None),
                ("--known", Path(args.known) if args.known else None),
                ("--log-dir", raw_log_dir),
                ("--root", Path(args.root) if args.root else None),
            ])
            summary_path.parent.mkdir(parents=True, exist_ok=True)
            _write_summary(summary_path, incomplete_summary("RUN INCOMPLETE: build or test execution did not finish"))

        jobs_raw = str(args.jobs)
        if not re.fullmatch(r"[1-9][0-9]*", jobs_raw):
            raise ValueError("--jobs must be a positive integer between 1 and 8 (machine envelope)")
        args.jobs = int(jobs_raw)
        if not 1 <= args.jobs <= 8:
            raise ValueError("--jobs must be between 1 and 8 (machine envelope)")
        try:
            args.timeout = float(args.timeout)
        except ValueError as exc:
            raise ValueError("--timeout must be a positive number") from exc
        if not math.isfinite(args.timeout) or args.timeout <= 0:
            raise ValueError("--timeout must be a positive number")
        artifacts_path = _parse_nonempty_path(args.artifacts, "--artifacts")
        root_path = _parse_nonempty_path(args.root, "--root")
        log_dir_path = _parse_nonempty_path(args.log_dir, "--log-dir")
        known_path = _parse_nonempty_path(args.known, "--known")
        if artifacts_path is None or root_path is None or log_dir_path is None:
            raise ValueError("--artifacts, --root, and --log-dir are required")
        _check_output_dir(log_dir_path, "--log-dir")
        if not root_path.is_dir():
            raise ValueError(f"--root ({root_path}) must be an existing directory")
        known, skips, alone, rows = read_known(known_path)
        if prepare == "build":
            _check_output_target(artifacts_path, "build artifacts", [
                ("--known", known_path),
                ("--summary", summary_path),
                ("--log-dir", log_dir_path),
                ("--root", root_path),
            ])
        else:
            _validate_readable_file(artifacts_path, "--artifacts", allow_devnull=False)
        if _stop_signal() is not None:
            raise ValueError(f"stopped by signal {_stop_signal()}")
        if prepare is not None:
            return 0
        with open(artifacts_path, encoding="utf-8") as fh:
            binaries = read_artifacts(fh)
    except (OSError, ValueError) as e:
        print(f"test_product: {e}", file=sys.stderr)
        return 2
    if not binaries:
        print("test_product: the build listed no test executables", file=sys.stderr)
        return 2
    missing = [b.executable for b in binaries if not Path(b.executable).is_file()]
    if missing:
        print(f"test_product: {len(missing)} test executables of the build are not on this machine "
              f"(first: {missing[0]}); run the tests where they were built", file=sys.stderr)
        return 2
    unexpected: list[str] = []
    for b in binaries:
        if b.key in rows and b.harness:
            unexpected.append(f"KNOWN LIST rows names {b.key}, which is not a tier program")
        elif b.key in rows:
            b.args = ("--entries-only",)
    try:
        log_dir_path.mkdir(parents=True, exist_ok=True)
        base_env = cargo_env(root_path)
        # A per-test log can coincide with an existing input even without links.
        input_paths = [artifacts_path, known_path, *(Path(b.executable) for b in binaries)]
        protected_inputs = frozenset((s.st_dev, s.st_ino) for s in (p.stat() for p in input_paths if p is not None))
        protected = (
            protected_inputs | frozenset({(summary_path.stat().st_dev, summary_path.stat().st_ino)})
            if summary_path is not None
            else protected_inputs
        )
    except (OSError, ValueError, tomllib.TOMLDecodeError) as e:
        print(f"test_product: {e}", file=sys.stderr)
        return 2
    started = time.monotonic()
    plans = [Plan(b, reason=f"skipped: {skips[b.key]}") for b in binaries if b.key in skips]
    with ThreadPoolExecutor(args.jobs) as pool:
        plans += list(pool.map(lambda b: plan_binary(b, base_env), [b for b in binaries if b.key not in skips]))
        parallel_units = [
            (p.binary, t)
            for p in plans
            if not p.reason
            for t in p.tests
            if t not in alone.get(p.binary.key, {})
        ]
        alone_units = [
            (p.binary, t)
            for p in plans
            if not p.reason
            for t in p.tests
            if t in alone.get(p.binary.key, {})
        ]
        run = partial(run_test_guarded, base_env=base_env, timeout=args.timeout, log_dir=log_dir_path,
                      protected=protected)
        raw_outcomes = list(pool.map(lambda unit: run(*unit), parallel_units))
    for binary, test in alone_units:
        raw_outcomes.append(run(binary, test))
    wall = time.monotonic() - started

    base_unexpected = list(unexpected)
    recorded_sig = _stop_signal()
    status, not_run_empty, still_known, now_passing, outcomes, binaries_run = _evaluate_run(
        plans, raw_outcomes, known, skips, alone, rows, unexpected, recorded_sig
    )

    def _apply_late_stop(stop_signum: int) -> None:
        nonlocal recorded_sig
        recorded_sig = stop_signum
        recomputed = list(base_unexpected)
        _evaluate_run(plans, raw_outcomes, known, skips, alone, rows, recomputed, stop_signum)
        recomputed.append(f"RUN STOPPED BY SIGNAL {stop_signum}")
        unexpected[:] = recomputed

    count = lambda s: sum(1 for v in status.values() if v == s)
    tests = lambda s: sum(1 for o in outcomes if o.status == s)
    alone_ran = sorted(
        f"{o.binary.key} {o.test}: {alone[o.binary.key][o.test]}"
        for o in outcomes
        if o.executed and o.test in alone.get(o.binary.key, {})
    )
    rows_ran = sorted(
        f"{o.binary.key}: {rows[o.binary.key]}"
        for o in outcomes
        if o.executed and o.binary.key in rows and not o.binary.harness
    )
    if recorded_sig is None:
        late_sig = _stop_signal()
        if late_sig is not None:
            _apply_late_stop(late_sig)
    else:
        unexpected.append(f"RUN STOPPED BY SIGNAL {recorded_sig}")
    summary = {
        "schema": "frob.test-product/1",
        "binaries_built": len(binaries),
        "binaries_run": binaries_run,
        "passed": count("passed"),
        "failed": count("failed"),
        "not_run": count("not-run"),
        "skipped": sorted(f"{k}: {r}" for k, r in skips.items() if k in status),
        "alone": alone_ran,
        "rows_only": rows_ran,
        "tests_passed": tests("passed"),
        "tests_failed": tests("failed"),
        "tests_not_run": tests("not-run"),
        "tests_ignored": sum(len(p.ignored) for p in plans),
        "unexpected": unexpected,
        "known_still_failing": still_known,
        "known_now_passing": now_passing,
        "wall_seconds": round(wall, 1),
    }
    try:
        print(f"test_product: {summary['binaries_built']} binaries built, {summary['binaries_run']} run, "
              f"{summary['passed']} passed, {summary['failed']} failed, {summary['not_run']} not run; "
              f"tests {summary['tests_passed']} passed, {summary['tests_failed']} failed, "
              f"{summary['tests_not_run']} not run, {summary['tests_ignored']} ignored; {wall:.0f} s wall")
        for line in summary["skipped"]:
            print(f"  skipped {line}")
        for line in not_run_empty:
            print(f"  not run {line}")
        for line in summary["rows_only"]:
            print(f"  rows only, no control ran: {line}")
        for line in summary["alone"]:
            print(f"  ran alone {line}")
        for line in still_known:
            print(f"  known failure {line}")
        for line in now_passing:
            print(f"  KNOWN FAILURE NOW PASSES {line}: remove it from the known list")
        for line in unexpected:
            print(f"  {line}")
        sys.stdout.flush()
    except OSError as e:
        try:
            devnull = os.open(os.devnull, os.O_WRONLY)
            try:
                os.dup2(devnull, sys.stdout.fileno())
            finally:
                os.close(devnull)
        except OSError:
            pass
        try:
            print(f"test_product: failed to write report: {e}", file=sys.stderr)
        except OSError:
            pass
        return 2
    post_print_sig = _stop_signal()
    if post_print_sig is not None and recorded_sig is None:
        _apply_late_stop(post_print_sig)
    if summary_path is not None:
        try:
            write_sig = _write_summary(
                summary_path,
                summary,
                protected=protected_inputs,
                on_stop=_apply_late_stop if recorded_sig is None else None,
            )
            if write_sig is not None:
                recorded_sig = write_sig
        except (OSError, ValueError) as e:
            print(f"test_product: {e}", file=sys.stderr)
            return 2
    final_sig = _stop_signal()
    if final_sig is not None:
        if recorded_sig is None:
            _apply_late_stop(final_sig)
            if summary_path is not None:
                try:
                    _write_summary(summary_path, summary, protected=protected_inputs)
                except (OSError, ValueError) as e:
                    print(f"test_product: {e}", file=sys.stderr)
        print(f"test_product: stopped by signal {final_sig}; the tests above that did not run were never started "
              f"or were killed", file=sys.stderr)
        return 2
    return 1 if unexpected or now_passing else 0


if __name__ == "__main__":
    sys.exit(main())
