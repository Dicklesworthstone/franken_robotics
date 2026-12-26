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
of its tests failed, else `not-run` when it was skipped, could not list its tests, or any test was
not run, else `passed`. Nothing that did not run is counted as passed.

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
import json
import os
import re
import signal
import subprocess
import sys
import tempfile
import time
import tomllib
from concurrent.futures import ThreadPoolExecutor
from dataclasses import dataclass, field
from pathlib import Path

RESULT_RE = re.compile(
    r"^test result: (ok|FAILED)\. (\d+) passed; (\d+) failed; (\d+) ignored; (\d+) measured; (\d+) filtered out"
)
HEADER_RE = re.compile(r"^test (\S+?)(?: - should panic)? \.\.\. ")
FAILED_RE = re.compile(r"^test (\S+?)(?: - should panic)? \.\.\. FAILED$")
SECTION_RE = re.compile(r"^---- (\S+) std(?:out|err) ----$")
SUMMARY_FAIL_RE = re.compile(r"^    (\S+)$")
LIB_KINDS = frozenset({"lib", "proc-macro", "rlib", "cdylib", "dylib", "staticlib"})
LIST_TIMEOUT_S = 300.0
_STOP_POLL_S = 0.05
_REAP_TIMEOUT_S = 60.0
_REAP_RETRY_S = 1.0

# Each child runs in its own session/process group (pgid == proc.pid), so a signal to the runner
# does not reach it directly. The signal handler only latches the first signal without locking,
# waiting, or signaling another process; the thread owning each Popen observes cancellation,
# kills the group only while its child is still unreaped, and reaps it before returning.
_STOP: list[int] = []


def _stop(signum: int, _frame) -> None:
    if not _STOP:
        _STOP.append(signum)


def _stop_signal() -> int | None:
    try:
        return _STOP[0]
    except IndexError:
        return None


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


def _terminate_and_reap(proc: subprocess.Popen) -> int | None:
    """SIGKILL proc's process group only while proc is still unreaped, then reap it."""
    if proc.returncode is not None:
        return proc.returncode
    # SAFETY: proc was started with start_new_session=True (pgid == proc.pid) and has not been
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


def _run_process(
    cmd: list[str],
    *,
    cwd: str,
    env: dict[str, str],
    stdout,
    stderr,
    timeout: float,
) -> _ProcResult:
    """Run one child in a new session, observing _STOP before spawn and throughout wait."""
    sig = _stop_signal()
    if sig is not None:
        return _ProcResult(returncode=None, stopped_by=sig)
    try:
        proc = subprocess.Popen(
            cmd,
            cwd=cwd,
            env=env,
            stdin=subprocess.DEVNULL,
            stdout=stdout,
            stderr=stderr,
            start_new_session=True,
        )
    except OSError as e:
        return _ProcResult(returncode=None, start_error=e)

    deadline = time.monotonic() + timeout
    try:
        while True:
            sig = _stop_signal()
            if sig is not None:
                rc = _terminate_and_reap(proc)
                return _ProcResult(returncode=rc, stopped_by=sig)
            remaining = deadline - time.monotonic()
            if remaining <= 0:
                _terminate_and_reap(proc)
                return _ProcResult(returncode=None, timed_out=True)
            try:
                rc = proc.wait(timeout=min(remaining, _STOP_POLL_S))
                return _ProcResult(returncode=rc)
            except subprocess.TimeoutExpired:
                continue
    except BaseException:
        if proc.returncode is None:
            _terminate_and_reap(proc)
        raise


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
        name, version = parse_package_id(msg["package_id"])
        tgt = msg["target"]
        kind = tgt["kind"][0] if tgt.get("kind") else "test"
        manifest_dir = str(Path(msg["manifest_path"]).parent)
        b = Binary(name, version, tgt["name"], kind, msg["executable"], manifest_dir,
                   uses_harness(manifest_dir, kind, tgt["name"]))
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
    for n, raw in enumerate(path.read_text().splitlines(), 1):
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


def parse_list(text: str) -> list[str]:
    """Test names from `--list --format terse` (benchmarks are not tests)."""
    return [line[: -len(": test")] for line in text.splitlines() if line.endswith(": test")]


def plan_binary(b: Binary, base_env: dict[str, str]) -> Plan:
    sig = _stop_signal()
    if sig is not None:
        return Plan(b, reason=f"run stopped by signal {sig}")
    if not b.harness:
        return Plan(b, [""])
    env = binary_env(b, base_env)
    lists = []
    for extra in ([], ["--ignored"]):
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
                return Plan(b, reason=f"listing its tests exited {res.returncode}: {last}")
            out_f.seek(0)
            stdout = out_f.read().decode("utf-8", errors="replace")
            lists.append(parse_list(stdout))
    listed, ignored = lists
    skip = set(ignored)
    return Plan(b, [t for t in listed if t not in skip], ignored)


def run_test_guarded(b: Binary, test: str, base_env: dict[str, str], timeout: float,
                     log_dir: Path) -> TestOutcome:
    """run_test, with any runner error recorded as that test not run instead of ending the run."""
    try:
        return run_test(b, test, base_env, timeout, log_dir)
    except Exception as e:  # noqa: BLE001 - one test's runner error must not lose every other result
        return TestOutcome(b, test, "not-run", f"runner error: {type(e).__name__}: {e}")


def safe_name(s: str) -> str:
    return re.sub(r"[^A-Za-z0-9_.:-]", "_", s) or "main"


def run_test(b: Binary, test: str, base_env: dict[str, str], timeout: float, log_dir: Path) -> TestOutcome:
    log = log_dir / safe_name(b.key.replace("/", "__")) / (safe_name(test) + ".log")
    sig = _stop_signal()
    if sig is not None:
        return TestOutcome(b, test, "not-run", f"run stopped by signal {sig}", log=str(log))
    log.parent.mkdir(parents=True, exist_ok=True)
    cmd = [b.executable, *b.args] if test == "" else [b.executable, "--exact", test]
    env = binary_env(b, base_env)
    start = time.monotonic()
    with open(log, "w") as out:
        res = _run_process(
            cmd,
            cwd=b.manifest_dir,
            env=env,
            stdout=out,
            stderr=subprocess.STDOUT,
            timeout=timeout,
        )
    if res.start_error is not None:
        return TestOutcome(b, test, "not-run", f"could not start: {res.start_error}", log=str(log))
    secs = time.monotonic() - start
    if res.stopped_by is not None:
        return TestOutcome(b, test, "not-run", f"run stopped by signal {res.stopped_by}",
                           seconds=secs, log=str(log))
    rc = res.returncode
    reason = f"timed out after {timeout:.0f} s" if res.timed_out else ""
    text = log.read_text(errors="replace")
    o = TestOutcome(b, test, "passed", "", "", secs, str(log))
    if rc is None:
        o.status, o.reason = "not-run", reason
        if parse_output(text)[3]:
            o.reason += " (its output has a result line: the tests ended, the process did not exit)"
    elif rc < 0:
        o.status, o.reason = "not-run", f"killed by signal {-rc}"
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
            o.status, o.reason = "not-run", "ran no test"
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


def main() -> int:
    ap = argparse.ArgumentParser(description=__doc__.split("\n\n")[0])
    ap.add_argument("--artifacts", required=True, type=Path, help="cargo --message-format=json output")
    ap.add_argument("--root", required=True, type=Path, help="workspace root (for .cargo/config.toml)")
    ap.add_argument("--known", type=Path, default=None)
    ap.add_argument("--jobs", type=int, default=8)
    ap.add_argument("--timeout", type=float, default=1800.0, help="seconds per test")
    ap.add_argument("--log-dir", required=True, type=Path)
    ap.add_argument("--summary", type=Path, default=None, help="write a JSON summary here")
    args = ap.parse_args()
    if not 1 <= args.jobs <= 8:
        print("test_product: --jobs must be between 1 and 8 (machine envelope)", file=sys.stderr)
        return 2
    try:
        with open(args.artifacts) as fh:
            binaries = read_artifacts(fh)
        known, skips, alone, rows = read_known(args.known)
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
    args.log_dir.mkdir(parents=True, exist_ok=True)
    base_env = cargo_env(args.root)
    started = time.monotonic()
    _STOP.clear()
    for signum in (signal.SIGTERM, signal.SIGINT):
        signal.signal(signum, _stop)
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
        outcomes = list(pool.map(lambda u: run_test_guarded(u[0], u[1], base_env, args.timeout, args.log_dir),
                                 parallel_units))
    for binary, test in alone_units:
        outcomes.append(run_test_guarded(binary, test, base_env, args.timeout, args.log_dir))
    wall = time.monotonic() - started

    by_key: dict[str, list[TestOutcome]] = {}
    for o in outcomes:
        by_key.setdefault(o.binary.key, []).append(o)
    status: dict[str, str] = {}
    still_known: list[str] = []
    now_passing: list[str] = []
    for p in sorted(plans, key=lambda p: p.binary.key):
        k = p.binary.key
        results = by_key.get(k, [])
        if p.reason:
            status[k] = "not-run"
            if not p.reason.startswith("skipped"):
                unexpected.append(f"NOT RUN {k}: {p.reason}")
            else:
                if k in known:
                    unexpected.append(f"KNOWN LIST known names {k}, which is also skipped")
                if k in alone:
                    unexpected.append(f"KNOWN LIST alone names {k}, which is also skipped")
                if k in rows:
                    unexpected.append(f"KNOWN LIST rows names {k}, which is also skipped")
            continue
        status[k] = ("failed" if any(o.status == "failed" for o in results)
                     else "not-run" if any(o.status == "not-run" for o in results) else "passed")
        expected = known.get(k, {})
        for o in results:
            name = f"{k} {o.test}" if o.test else k
            if o.status == "failed" and o.known_matchable and o.test in expected:
                still_known.append(f"{name} ({expected[o.test]})")
            elif o.status == "failed":
                detail = o.panic or "(no panic line)"
                unexpected.append(f"FAILED {name}: {o.reason + ': ' if o.reason else ''}{detail}")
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

    count = lambda s: sum(1 for v in status.values() if v == s)
    tests = lambda s: sum(1 for o in outcomes if o.status == s)
    alone_ran = sorted(
        f"{b.key} {t}: {alone[b.key][t]}"
        for b, t in alone_units
    )
    summary = {
        "schema": "frob.test-product/1",
        "binaries_built": len(binaries),
        "binaries_run": len(binaries) - len(skips.keys() & status.keys()),
        "passed": count("passed"),
        "failed": count("failed"),
        "not_run": count("not-run"),
        "skipped": sorted(f"{k}: {r}" for k, r in skips.items() if k in status),
        "alone": alone_ran,
        "rows_only": sorted(f"{k}: {r}" for k, r in rows.items() if k in status),
        "tests_passed": tests("passed"),
        "tests_failed": tests("failed"),
        "tests_not_run": tests("not-run"),
        "tests_ignored": sum(len(p.ignored) for p in plans),
        "unexpected": unexpected,
        "known_still_failing": still_known,
        "known_now_passing": now_passing,
        "wall_seconds": round(wall, 1),
    }
    if args.summary:
        args.summary.write_text(json.dumps(summary, indent=1) + "\n")
    print(f"test_product: {summary['binaries_built']} binaries built, {summary['binaries_run']} run, "
          f"{summary['passed']} passed, {summary['failed']} failed, {summary['not_run']} not run; "
          f"tests {summary['tests_passed']} passed, {summary['tests_failed']} failed, "
          f"{summary['tests_not_run']} not run, {summary['tests_ignored']} ignored; {wall:.0f} s wall")
    for line in summary["skipped"]:
        print(f"  skipped {line}")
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
    sig = _stop_signal()
    if sig is not None:
        print(f"test_product: stopped by signal {sig}; the tests above that did not run were never started "
              f"or were killed", file=sys.stderr)
        return 2
    return 1 if unexpected or now_passing else 0


if __name__ == "__main__":
    sys.exit(main())
