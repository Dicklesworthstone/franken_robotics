#!/usr/bin/env python3
"""Run every product test binary that one `cargo test --no-run` built, in parallel (RC2-07).

Input is the JSON message stream of `cargo test --workspace --no-run --message-format=json…`.
Each test executable runs with the environment cargo would give it (cwd = its package root,
CARGO_MANIFEST_DIR, CARGO_PKG_*, the `[env]` table of `.cargo/config.toml`, RUSTUP_TOOLCHAIN
from `rust-toolchain.toml`), at most `--jobs` at a time with RUST_TEST_THREADS=1 each, so the
run stays inside the machine envelope's core budget.

Every binary ends in exactly one class: `passed`, `failed` (a test reported FAILED, or the
binary exited non-zero after printing its results), or `not-run` (skipped by the known list,
timed out, killed by a signal, or exited before printing a result line). A `not-run` binary is
never counted as passed.

The known list (`scripts/test_product.known`) has two kinds of line:
  known <package>/<target> <test name> <bead id> <reason…>   a failure that is tracked elsewhere
  skip  <package>/<target> <reason…>                         a binary this runner does not start
A known failure that passes is reported, and fails the run, so the list cannot go stale.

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
import time
import tomllib
from concurrent.futures import ThreadPoolExecutor
from dataclasses import dataclass, field
from pathlib import Path

RESULT_RE = re.compile(
    r"^test result: (ok|FAILED)\. (\d+) passed; (\d+) failed; (\d+) ignored; (\d+) measured; (\d+) filtered out"
)
FAILED_RE = re.compile(r"^test (\S+) \.\.\. FAILED$")
SECTION_RE = re.compile(r"^---- (\S+) stdout ----$")


@dataclass
class Binary:
    package: str
    version: str
    target: str
    kind: str
    executable: str
    manifest_dir: str

    @property
    def key(self) -> str:
        return f"{self.package}/{self.target}" if self.kind != "lib" else f"{self.package}/lib"


@dataclass
class Outcome:
    binary: Binary
    status: str  # passed | failed | not-run
    reason: str = ""
    passed: int = 0
    failed: int = 0
    ignored: int = 0
    failures: dict[str, str] = field(default_factory=dict)  # test name -> first panic line
    seconds: float = 0.0
    log: str = ""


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


def read_artifacts(stream) -> list[Binary]:
    found: dict[str, Binary] = {}
    for line in stream:
        line = line.strip()
        if not line.startswith("{"):
            continue
        try:
            msg = json.loads(line)
        except json.JSONDecodeError:
            continue
        if msg.get("reason") != "compiler-artifact" or not msg.get("executable"):
            continue
        if not msg.get("profile", {}).get("test"):
            continue
        name, version = parse_package_id(msg["package_id"])
        tgt = msg["target"]
        kind = tgt["kind"][0] if tgt.get("kind") else "test"
        b = Binary(name, version, tgt["name"], kind, msg["executable"],
                   str(Path(msg["manifest_path"]).parent))
        found[b.executable] = b
    return sorted(found.values(), key=lambda b: (b.package, b.kind != "lib", b.target))


def read_known(path: Path | None) -> tuple[dict[str, dict[str, str]], dict[str, str]]:
    """(known failures: binary key -> {test name -> 'bead: reason'}, skips: key -> reason)."""
    known: dict[str, dict[str, str]] = {}
    skips: dict[str, str] = {}
    if path is None:
        return known, skips
    for n, raw in enumerate(path.read_text().splitlines(), 1):
        line = raw.strip()
        if not line or line.startswith("#"):
            continue
        parts = line.split()
        if parts[0] == "known" and len(parts) >= 5:
            known.setdefault(parts[1], {})[parts[2]] = f"{parts[3]}: {' '.join(parts[4:])}"
        elif parts[0] == "skip" and len(parts) >= 3:
            skips[parts[1]] = " ".join(parts[2:])
        else:
            raise ValueError(f"{path}:{n}: expected `known KEY TEST BEAD REASON…` or `skip KEY REASON…`")
    return known, skips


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


def parse_output(text: str) -> tuple[int, int, int, bool, dict[str, str]]:
    """(passed, failed, ignored, saw a result line, failing test -> first panic line)."""
    passed = failed = ignored = 0
    saw = False
    failing: list[str] = []
    panics: dict[str, str] = {}
    section = None
    for line in text.splitlines():
        m = RESULT_RE.match(line)
        if m:
            saw = True
            passed += int(m.group(2))
            failed += int(m.group(3))
            ignored += int(m.group(4))
            continue
        m = FAILED_RE.match(line)
        if m:
            failing.append(m.group(1))
            continue
        m = SECTION_RE.match(line)
        if m:
            section = m.group(1)
            continue
        if section and section not in panics and "panicked at" in line:
            panics[section] = line.strip()
        elif section and panics.get(section, "").endswith(":") and line.strip():
            panics[section] += " " + line.strip()  # the message follows `panicked at file:line:col:`
            section = None
    return passed, failed, ignored, saw, {t: panics.get(t, "") for t in failing}


def run_one(b: Binary, base_env: dict[str, str], timeout: float, log_dir: Path) -> Outcome:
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
        "RUST_TEST_THREADS": env.get("RUST_TEST_THREADS", "1"),
    })
    deps = str(Path(b.executable).parent)
    for var in ("DYLD_FALLBACK_LIBRARY_PATH", "LD_LIBRARY_PATH"):
        env[var] = deps + (os.pathsep + env[var] if env.get(var) else "")
    log = log_dir / (b.key.replace("/", "__") + ".log")
    start = time.monotonic()
    with open(log, "w") as out:
        proc = subprocess.Popen([b.executable], cwd=b.manifest_dir, env=env, stdout=out,
                                stderr=subprocess.STDOUT, start_new_session=True)
        try:
            rc = proc.wait(timeout=timeout)
            reason = ""
        except subprocess.TimeoutExpired:
            os.killpg(proc.pid, signal.SIGKILL)
            proc.wait()
            rc, reason = None, f"timed out after {timeout:.0f} s"
    secs = time.monotonic() - start
    passed, failed, ignored, saw, failures = parse_output(log.read_text(errors="replace"))
    o = Outcome(b, "passed", "", passed, failed, ignored, failures, secs, str(log))
    if rc is None:
        o.status, o.reason = "not-run", reason
    elif rc < 0:
        o.status, o.reason = "not-run", f"killed by signal {-rc}"
    elif not saw:
        o.status, o.reason = "not-run", f"exited {rc} before printing a result line"
    elif failures or failed or rc != 0:
        o.status = "failed"
        if not failures:
            o.reason = f"exited {rc} with {failed} failed and no FAILED line"
    return o


def main() -> int:
    ap = argparse.ArgumentParser(description=__doc__.split("\n\n")[0])
    ap.add_argument("--artifacts", required=True, type=Path, help="cargo --message-format=json output")
    ap.add_argument("--root", required=True, type=Path, help="workspace root (for .cargo/config.toml)")
    ap.add_argument("--known", type=Path, default=None)
    ap.add_argument("--jobs", type=int, default=8)
    ap.add_argument("--timeout", type=float, default=1800.0, help="seconds per binary")
    ap.add_argument("--log-dir", required=True, type=Path)
    ap.add_argument("--summary", type=Path, default=None, help="write a JSON summary here")
    args = ap.parse_args()
    if not 1 <= args.jobs <= 8:
        print("test_product: --jobs must be between 1 and 8 (machine envelope)", file=sys.stderr)
        return 2
    try:
        with open(args.artifacts) as fh:
            binaries = read_artifacts(fh)
        known, skips = read_known(args.known)
    except (OSError, ValueError) as e:
        print(f"test_product: {e}", file=sys.stderr)
        return 2
    if not binaries:
        print("test_product: the build listed no test executables", file=sys.stderr)
        return 2
    args.log_dir.mkdir(parents=True, exist_ok=True)
    base_env = cargo_env(args.root)
    started = time.monotonic()
    to_run = [b for b in binaries if b.key not in skips]
    outcomes = [Outcome(b, "not-run", f"skipped: {skips[b.key]}") for b in binaries if b.key in skips]
    # Longest-known first would need history; package order keeps logs predictable.
    with ThreadPoolExecutor(args.jobs) as pool:
        outcomes += list(pool.map(lambda b: run_one(b, base_env, args.timeout, args.log_dir), to_run))
    wall = time.monotonic() - started

    unexpected: list[str] = []
    still_known: list[str] = []
    now_passing: list[str] = []
    for o in sorted(outcomes, key=lambda o: o.binary.key):
        k = o.binary.key
        expected = known.get(k, {})
        for test, panic in o.failures.items():
            if test in expected:
                still_known.append(f"{k} {test} ({expected[test]})")
            else:
                unexpected.append(f"FAILED {k} {test}: {panic or '(no panic line)'}")
        if o.status == "failed" and not o.failures:
            unexpected.append(f"FAILED {k}: {o.reason}")
        if o.status == "not-run" and not o.reason.startswith("skipped"):
            unexpected.append(f"NOT RUN {k}: {o.reason}")
        if o.status != "not-run":
            for test, why in expected.items():
                if test not in o.failures:
                    now_passing.append(f"{k} {test} ({why})")
    for key in known:
        if key not in {b.key for b in binaries}:
            unexpected.append(f"KNOWN LIST names {key}, which the build did not produce")

    count = lambda s: sum(1 for o in outcomes if o.status == s)
    summary = {
        "schema": "frob.test-product/1",
        "binaries_built": len(binaries),
        "binaries_run": len(to_run),
        "passed": count("passed"),
        "failed": count("failed"),
        "not_run": count("not-run"),
        "skipped": sorted(f"{k}: {r}" for k, r in skips.items()),
        "tests_passed": sum(o.passed for o in outcomes),
        "tests_failed": sum(o.failed for o in outcomes),
        "tests_ignored": sum(o.ignored for o in outcomes),
        "unexpected": unexpected,
        "known_still_failing": still_known,
        "known_now_passing": now_passing,
        "wall_seconds": round(wall, 1),
    }
    if args.summary:
        args.summary.write_text(json.dumps(summary, indent=1) + "\n")
    print(f"test_product: {len(binaries)} binaries built, {len(to_run)} run, {summary['passed']} passed, "
          f"{summary['failed']} failed, {summary['not_run']} not run; tests {summary['tests_passed']} passed, "
          f"{summary['tests_failed']} failed, {summary['tests_ignored']} ignored; {wall:.0f} s wall")
    for line in summary["skipped"]:
        print(f"  skipped {line}")
    for line in still_known:
        print(f"  known failure {line}")
    for line in now_passing:
        print(f"  KNOWN FAILURE NOW PASSES {line}: remove it from the known list")
    for line in unexpected:
        print(f"  {line}")
    return 1 if unexpected or now_passing else 0


if __name__ == "__main__":
    sys.exit(main())
