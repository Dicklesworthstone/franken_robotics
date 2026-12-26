#!/usr/bin/env python3
"""Unit tests and negative controls for test_product_run.py (RC2-07).

The runner is driven with small shell programs that answer `--list --format terse [--ignored]` and
`--exact NAME` the way libtest binaries do. Each test lands in its class: passed, failed (naming
the test and its panic line), or not run (killed, timed out, no result line, ran nothing). No
killed or unfinished test may count as passed.
Run: python3 scripts/lib/tests/test_test_product_run.py
"""
from __future__ import annotations

import json
import os
import select
import shutil
import signal
import stat
import subprocess
import sys
import tempfile
import time
import unittest
from contextlib import contextmanager, redirect_stdout
from pathlib import Path

LIB_DIR = Path(__file__).resolve().parents[1]
RUNNER = LIB_DIR / "test_product_run.py"
if str(LIB_DIR) not in sys.path:
    sys.path.insert(0, str(LIB_DIR))

import test_product_run as tpr

FAILING = """running 2 tests
test good ... ok
test bad_margin ... FAILED

failures:

---- bad_margin stdout ----

thread 'bad_margin' panicked at crates/x/tests/t.rs:38:5:
margin 0 is not > 0
note: run with `RUST_BACKTRACE=1` environment variable to display a backtrace


failures:
    bad_margin

test result: FAILED. 1 passed; 1 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.00s
"""


def ok_output(name: str) -> str:
    return (f"\nrunning 1 test\ntest {name} ... ok\n\n"
            "test result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 2 filtered out; finished in 0.00s\n\n")


def fail_output(name: str, message: str) -> str:
    return (f"\nrunning 1 test\ntest {name} ... FAILED\n\nfailures:\n\n---- {name} stdout ----\n\n"
            f"thread '{name}' panicked at crates/x/tests/t.rs:38:5:\n{message}\n"
            "note: run with `RUST_BACKTRACE=1` environment variable to display a backtrace\n\n\n"
            f"failures:\n    {name}\n\n"
            "test result: FAILED. 0 passed; 1 failed; 0 ignored; 0 measured; 2 filtered out; finished in 0.00s\n\n")


BEHAVIOUR = {
    "ok": lambda n: f"cat <<'EOF'\n{ok_output(n)}EOF\n",
    "should-panic-ok": lambda n: (
        f"cat <<'EOF'\n\nrunning 1 test\ntest {n} - should panic ... ok\n\n"
        "test result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 2 filtered out; finished in 0.00s\n\nEOF\n"
    ),
    "should-panic-fail": lambda n: (
        f"cat <<'EOF'\n\nrunning 1 test\ntest {n} - should panic ... FAILED\n\nfailures:\n\n"
        f"---- {n} stdout ----\nnote: test did not panic as expected\n\nfailures:\n    {n}\n\n"
        "test result: FAILED. 0 passed; 1 failed; 0 ignored; 0 measured; 2 filtered out; finished in 0.00s\n\nEOF\nexit 101\n"
    ),
    "wrong-ok": lambda _n: f"cat <<'EOF'\n{ok_output('different_test')}EOF\n",
    "wrong-fail": lambda _n: f"cat <<'EOF'\n{fail_output('different_test', 'wrong test failed')}EOF\nexit 101\n",
    "split-ok": lambda n: (
        f"cat <<'EOF'\n\nrunning 1 test\ntest {n} ... child_line count=100\nok\n\n"
        "test result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 2 filtered out; finished in 0.00s\n\nEOF\n"
    ),
    "split-wrong-ok": lambda _n: (
        "cat <<'EOF'\n\nrunning 1 test\ntest different_test ... child_line count=100\nok\n\n"
        "test result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 2 filtered out; finished in 0.00s\n\nEOF\n"
    ),
    "split-fail": lambda n: (
        f"cat <<'EOF'\n\nrunning 1 test\ntest {n} ... child_line count=100\nFAILED\n\nfailures:\n\n"
        f"---- {n} stdout ----\n\nthread '{n}' panicked at crates/x/tests/t.rs:38:5:\nmargin 0 is not > 0\n\n"
        f"failures:\n    {n}\n\n"
        "test result: FAILED. 0 passed; 1 failed; 0 ignored; 0 measured; 2 filtered out; finished in 0.00s\n\nEOF\nexit 101\n"
    ),
    "fail-exit0": lambda n: f"cat <<'EOF'\n{fail_output(n, 'failed but exited zero')}EOF\nexit 0\n",
    "fail-exit1": lambda n: f"cat <<'EOF'\n{fail_output(n, 'failed with non-101 exit')}EOF\nexit 1\n",
    "fail": lambda n: f"cat <<'EOF'\n{fail_output(n, 'margin 0 is not > 0')}EOF\nexit 101\n",
    "kill": lambda n: f"cat <<'EOF'\n{ok_output(n)}EOF\nkill -9 $$\n",
    "sleep": lambda n: "sleep 30\n",
    "silent": lambda n: "echo starting\nexit 0\n",
    "ok-exit1": lambda n: f"cat <<'EOF'\n{ok_output(n)}EOF\nexit 1\n",
    "nothing": lambda n: "printf '\\nrunning 0 tests\\n\\ntest result: ok. 0 passed; 0 failed; 0 ignored; 0 measured; 3 filtered out; finished in 0.00s\\n'\n",
    "env": lambda n: ('[ "$(cd "$CARGO_MANIFEST_DIR" && pwd -P)" = "$(pwd -P)" ] && [ "$CARGO_PKG_NAME" = p ] '
                      '&& [ "$FROB_X" = 1 ] && [ "$RUST_TEST_THREADS" = 1 ] || exit 3\n'
                      f"cat <<'EOF'\n{ok_output(n)}EOF\n"),
}


def fake_libtest(directory: Path, name: str, tests: dict[str, str], ignored: tuple[str, ...] = (),
                 list_rc: int = 0) -> str:
    """A shell program that lists `tests` (plus `ignored`) and runs one with `--exact NAME`."""
    listing = "".join(f"{t}: test\n" for t in [*tests, *ignored])
    ignored_listing = "".join(f"{t}: test\n" for t in ignored)
    cases = "".join(f"  {t})\n{BEHAVIOUR[b](t)}    ;;\n" for t, b in tests.items())
    body = (f'if [ "$1" = --list ]; then\n'
            f'  if [ "$4" = --ignored ]; then\n    cat <<\'EOF\'\n{ignored_listing}EOF\n    exit 0\n  fi\n'
            f"  cat <<'EOF'\n{listing}EOF\n  exit {list_rc}\nfi\n"
            '[ "$1" = --exact ] || exit 64\n'
            f'case "$2" in\n{cases}  *)\n{BEHAVIOUR["nothing"]("")}    ;;\nesac\n')
    path = directory / name
    path.write_text("#!/bin/sh\n" + body)
    path.chmod(path.stat().st_mode | stat.S_IXUSR)
    return str(path)


def program(directory: Path, name: str, body: str) -> str:
    path = directory / name
    path.write_text("#!/bin/sh\n" + body)
    path.chmod(path.stat().st_mode | stat.S_IXUSR)
    return str(path)


@contextmanager
def _liveness_guard(path: Path):
    """Hold the sole write fd to a FIFO; closing on exit gives surviving fixture children EOF."""
    os.mkfifo(path)
    r_fd = os.open(path, os.O_RDONLY | os.O_NONBLOCK)
    try:
        w_fd = os.open(path, os.O_WRONLY)
    finally:
        os.close(r_fd)
    try:
        yield
    finally:
        os.close(w_fd)


@contextmanager
def _fifo_reader(path: Path):
    """Open a readiness FIFO non-blockingly and always close its descriptor."""
    os.mkfifo(path)
    fd = os.open(path, os.O_RDWR | os.O_NONBLOCK)
    try:
        yield fd
    finally:
        os.close(fd)


def _read_fifo_line(fd: int, timeout: float = 10.0) -> str:
    """Read one newline-terminated line from a nonblocking FIFO fd without sleep loops."""
    deadline = time.monotonic() + timeout
    buf = bytearray()
    while True:
        remaining = deadline - time.monotonic()
        if remaining <= 0:
            raise TimeoutError(f"FIFO readiness line not received within {timeout:.1f}s (got {bytes(buf)!r})")
        ready, _, _ = select.select([fd], [], [], remaining)
        if not ready:
            continue
        try:
            chunk = os.read(fd, 4096)
        except BlockingIOError:
            continue
        if not chunk:
            continue
        buf.extend(chunk)
        if b"\n" in buf:
            return buf.split(b"\n", 1)[0].decode("utf-8")


def _wait_gone(pid: int, timeout: float = 5.0) -> bool:
    """Wait up to `timeout` seconds for `pid` to disappear from the process table."""
    deadline = time.monotonic() + timeout
    while True:
        try:
            os.kill(pid, 0)
        except ProcessLookupError:
            return True
        except PermissionError:
            return False
        if time.monotonic() >= deadline:
            return False
        time.sleep(0.01)


def _stop_owned(proc: subprocess.Popen) -> None:
    """Terminate an owned session-leader Popen only while still unreaped, then reap it."""
    if proc.returncode is not None:
        return
    tpr._kill_group(proc.pid)
    try:
        proc.wait(timeout=5.0)
    except subprocess.TimeoutExpired:
        pass


def _tree_wait_snippet(guard: Path, ready: Path) -> str:
    """Shell snippet: spawn a descendant inheriting stdout/stderr, report both PIDs, block until killed or guard EOF."""
    return (
        f'exec 3< "{guard}"\n'
        '( IFS= read -r _ <&3 ) &\n'
        'gpid=$!\n'
        f'printf \'%s %s\\n\' "$$" "$gpid" > "{ready}"\n'
        'wait "$gpid"\n'
    )


def artifact(package: str, target: str, kind: str, exe: str, manifest_dir: str) -> str:
    return json.dumps({
        "reason": "compiler-artifact",
        "package_id": f"path+file://{manifest_dir}#{package}@0.1.0",
        "manifest_path": f"{manifest_dir}/Cargo.toml",
        "target": {"name": target, "kind": [kind]},
        "profile": {"test": True},
        "executable": exe,
    })


class Parsing(unittest.TestCase):
    def test_package_id_forms(self):
        self.assertEqual(tpr.parse_package_id("path+file:///w/crates/frob-core#0.0.1"), ("frob-core", "0.0.1"))
        self.assertEqual(tpr.parse_package_id("path+file:///w/x#frob-cli@0.2.0"), ("frob-cli", "0.2.0"))
        self.assertEqual(tpr.parse_package_id("frob-io 0.0.1 (path+file:///w)"), ("frob-io", "0.0.1"))

    def test_output_with_panic(self):
        passed, failed, ignored, saw, failures = tpr.parse_output(FAILING)
        self.assertEqual((passed, failed, ignored, saw), (1, 1, 0, True))
        self.assertEqual(list(failures), ["bad_margin"])
        self.assertIn("t.rs:38:5", failures["bad_margin"])
        self.assertIn("margin 0 is not > 0", failures["bad_margin"])

    def test_captured_stdout_after_panic_cannot_spoof_test_lines(self):
        spoofed = (
            "running 1 test\n"
            "test bad_margin ... FAILED\n\n"
            "failures:\n\n"
            "---- bad_margin stdout ----\n"
            "thread 'bad_margin' panicked at crates/x/tests/t.rs:38:5:\n"
            "margin 0 is not > 0\n"
            "test spoofed_pass ... ok\n"
            "test result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out\n\n"
            "failures:\n"
            "    bad_margin\n\n"
            "test result: FAILED. 0 passed; 1 failed; 0 ignored; 0 measured; 0 filtered out\n"
        )
        parsed = tpr.parse_libtest_output(spoofed)
        self.assertEqual(parsed.passed, 0)
        self.assertEqual(parsed.failed, 1)
        self.assertEqual(parsed.started_tests, ["bad_margin"])
        self.assertEqual(list(parsed.failures), ["bad_margin"])
        self.assertEqual(parsed.result_statuses, ["FAILED"])

    def test_captured_stdout_with_failures_header_cannot_spoof_summary_or_ok_result(self):
        # A test printing a literal `failures:` block (e.g. testing nested libtest output)
        # must not exit the captured-stdout section early, inject spoofed failure names, or
        # let a subsequent `test result: ok.` inside captured stdout be counted.
        nested_failure_stdout = (
            "running 1 test\n"
            "test bad_margin ... FAILED\n\n"
            "failures:\n\n"
            "---- bad_margin stdout ----\n"
            "---- fake_section stdout ----\n"
            "failures:\n"
            "    spoofed_fail_name\n\n"
            "test result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out\n"
            "test spoofed_pass ... ok\n"
            "thread 'bad_margin' panicked at crates/x/tests/t.rs:38:5:\n"
            "margin 0 is not > 0\n\n"
            "failures:\n"
            "    bad_margin\n\n"
            "test result: FAILED. 0 passed; 1 failed; 0 ignored; 0 measured; 0 filtered out\n"
        )
        parsed = tpr.parse_libtest_output(nested_failure_stdout)
        self.assertEqual(parsed.passed, 0)
        self.assertEqual(parsed.failed, 1)
        self.assertEqual(parsed.started_tests, ["bad_margin"])
        self.assertEqual(list(parsed.failures), ["bad_margin"])
        self.assertEqual(parsed.result_statuses, ["FAILED"])
        self.assertIn("margin 0 is not > 0", parsed.failures["bad_margin"])

    def test_captured_stdout_failures_before_aborted_tail_cannot_spoof_ok(self):
        # Even if a failing test prints `failures:` + `test result: ok.` inside captured stdout
        # and terminates before libtest emits its real failing tail, it must not read as ok.
        truncated_spoof = (
            "running 1 test\n"
            "test bad_margin ... FAILED\n\n"
            "failures:\n\n"
            "---- bad_margin stdout ----\n"
            "failures:\n"
            "    spoofed_fail_name\n\n"
            "test result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out\n"
        )
        parsed = tpr.parse_libtest_output(truncated_spoof)
        self.assertFalse(parsed.saw_result)
        self.assertEqual(parsed.passed, 0)
        self.assertEqual(parsed.result_statuses, [])
        self.assertEqual(list(parsed.failures), ["bad_margin"])

    def test_same_named_bin_and_test_targets_do_not_collide(self):
        lines = [
            artifact("p", "p", "lib", "/w/p-lib", "/w/p"),
            artifact("p", "lib", "test", "/w/p-test-lib", "/w/p"),
            artifact("p", "cli", "bin", "/w/p-bin-cli", "/w/p"),
            artifact("p", "cli", "test", "/w/p-test-cli", "/w/p"),
            artifact("q", "q", "proc-macro", "/w/q-pm", "/w/q"),
            json.dumps({"reason": "build-finished", "success": True}),
        ]
        bins = tpr.read_artifacts(lines)
        self.assertEqual(
            [(b.package, b.kind, b.target, b.key) for b in bins],
            [
                ("p", "lib", "p", "p/lib"),
                ("p", "bin", "cli", "p/bin:cli"),
                ("p", "test", "cli", "p/cli"),
                ("p", "test", "lib", "p/test:lib"),
                ("q", "proc-macro", "q", "q/lib"),
            ],
        )

    def test_duplicate_binary_key_from_distinct_executables_is_refused(self):
        lines = [
            artifact("p", "dup", "test", "/w/p-dup-1", "/w/p"),
            artifact("p", "dup", "test", "/w/p-dup-2", "/w/p"),
            json.dumps({"reason": "build-finished", "success": True}),
        ]
        with self.assertRaises(ValueError) as cm:
            tpr.read_artifacts(lines)
        self.assertIn("duplicate test binary key p/dup", str(cm.exception))

    def test_shared_executable_for_distinct_identities_is_refused(self):
        done = json.dumps({"reason": "build-finished", "success": True})
        # Identical repeated Cargo lines remain deduplicated to one binary.
        repeated = artifact("p", "repeat", "test", "/w/p-repeat", "/w/p")
        bins = tpr.read_artifacts([repeated, repeated, done])
        self.assertEqual([(b.key, b.executable) for b in bins], [("p/repeat", "/w/p-repeat")])

        # Two distinct binary identities sharing one executable path must refuse instead of dropping one.
        diff_version = json.dumps({
            "reason": "compiler-artifact",
            "package_id": "path+file:///w/p#p@0.2.0",
            "manifest_path": "/w/p/Cargo.toml",
            "target": {"name": "same", "kind": ["test"]},
            "profile": {"test": True},
            "executable": "/w/p-same-shared",
        })
        cases = [
            (
                "distinct targets",
                [artifact("p", "first", "test", "/w/p-shared", "/w/p"),
                 artifact("p", "second", "test", "/w/p-shared", "/w/p"), done],
                "/w/p-shared",
            ),
            (
                "distinct kinds",
                [artifact("p", "cli", "bin", "/w/p-cli-shared", "/w/p"),
                 artifact("p", "cli", "test", "/w/p-cli-shared", "/w/p"), done],
                "/w/p-cli-shared",
            ),
            (
                "distinct manifest_dir",
                [artifact("p", "same", "test", "/w/p-dir-shared", "/w/p1"),
                 artifact("p", "same", "test", "/w/p-dir-shared", "/w/p2"), done],
                "/w/p-dir-shared",
            ),
            (
                "distinct version",
                [artifact("p", "same", "test", "/w/p-same-shared", "/w/p"),
                 diff_version, done],
                "/w/p-same-shared",
            ),
        ]
        for label, lines, exe in cases:
            with self.subTest(case=label):
                with self.assertRaises(ValueError) as cm:
                    tpr.read_artifacts(lines)
                self.assertIn(exe, str(cm.exception))

    def test_list_keeps_tests_not_benchmarks(self):
        # Pinned libtest (`console.rs` + `formatters/terse.rs`) emits `<name>: test` or `<name>: benchmark`.
        self.assertEqual(tpr.parse_list(""), [])
        self.assertEqual(tpr.parse_list("big: benchmark\n"), [])
        self.assertEqual(tpr.parse_list("a: test\nm::b: test\nbig: benchmark\n"), ["a", "m::b"])

    def test_list_rejects_malformed_empty_duplicate_and_non_terse_lines(self):
        bad_cases = [
            ("wrong bench suffix", "big: bench\n"),
            ("wrong tests suffix", "a: tests\n"),
            ("pretty summary line", "0 tests, 0 benchmarks\n"),
            ("running header", "running 0 tests\n"),
            ("usage help text", "Usage: mybin [OPTIONS]\n"),
            ("trailing blank line", "a: test\n\n"),
            ("leading blank line", "\na: test\n"),
            ("only newline", "\n"),
            ("whitespace-only line", "   \n"),
            ("empty test name", ": test\n"),
            ("empty benchmark name", ": benchmark\n"),
            ("spaces-only test name", "   : test\n"),
            ("leading space in name", " a: test\n"),
            ("trailing space in name", "a : test\n"),
            ("internal space in name", "a b: test\n"),
            ("tab in name", "a\tb: test\n"),
            ("trailing space after kind", "a: test \n"),
            ("carriage return", "a: test\r\n"),
            ("ansi control char", "\x1b[32ma: test\n"),
            ("nul control char", "a\x00b: test\n"),
            ("duplicate test", "a: test\na: test\n"),
            ("duplicate benchmark", "big: benchmark\nbig: benchmark\n"),
            ("test and benchmark share name", "a: test\na: benchmark\n"),
        ]
        for label, sample in bad_cases:
            with self.subTest(case=label):
                with self.assertRaises(ValueError, msg=label):
                    tpr.parse_list(sample)

    def test_only_test_profile_executables(self):
        lines = [
            artifact("p", "t", "test", "/bin/true", "/w/p"),
            json.dumps({"reason": "compiler-artifact", "package_id": "p 0.1.0 (x)", "manifest_path": "/w/p/Cargo.toml",
                        "target": {"name": "p", "kind": ["bin"]}, "profile": {"test": False}, "executable": "/w/p/bin"}),
            json.dumps({"reason": "build-finished", "success": True}),
            "not json",
        ]
        bins = tpr.read_artifacts(lines)
        self.assertEqual([(b.package, b.target, b.key) for b in bins], [("p", "t", "p/t")])

    def test_only_one_complete_successful_build_is_accepted(self):
        art = artifact("p", "t", "test", "/bin/true", "/w/p")
        done = json.dumps({"reason": "build-finished", "success": True})
        failed = json.dumps({"reason": "build-finished", "success": False})
        self.assertEqual(len(tpr.read_artifacts([art, done])), 1)
        for lines, why in (([art], "no build-finished"), ([art, failed], "failed build"),
                           ([art, done, art, done], "2 build-finished"), ([art[:-9], done], "not complete JSON")):
            with self.assertRaises(ValueError, msg=why) as cm:
                tpr.read_artifacts(lines)
            self.assertIn(why.split()[-1], str(cm.exception))

    def test_harness_false_is_read_from_the_manifest(self):
        with tempfile.TemporaryDirectory() as d:
            (Path(d) / "Cargo.toml").write_text(
                '[package]\nname = "p"\n[[test]]\nname = "probe"\nharness = false\n[[test]]\nname = "plain"\n')
            self.assertFalse(tpr.uses_harness(d, "test", "probe"))
            self.assertTrue(tpr.uses_harness(d, "test", "plain"))
            self.assertTrue(tpr.uses_harness(d, "lib", "p"))

    def test_known_file(self):
        with tempfile.TemporaryDirectory() as d:
            p = Path(d) / "known"
            p.write_text("# c\nknown a/t one frob-x-1 because\nskip a/slow starts cargo\nalone a/t timed wall-clock budget\n"
                         "rows a/tier controls build mutants\n")
            self.assertEqual(
                tpr.read_known(p),
                (
                    {"a/t": {"one": "frob-x-1: because"}},
                    {"a/slow": "starts cargo"},
                    {"a/t": {"timed": "wall-clock budget"}},
                    {"a/tier": "controls build mutants"},
                ),
            )
            for bad in ("known a/t one\n", "alone a/t one\n", "rows a/tier\n", "bogus a/t reason\n"):
                p.write_text(bad)
                with self.assertRaises(ValueError, msg=bad):
                    tpr.read_known(p)


class Classification(unittest.TestCase):
    """One test, one process: each behaviour lands in exactly one class."""

    def setUp(self):
        self.dir = tempfile.TemporaryDirectory()
        self.d = Path(self.dir.name)
        self.logs = self.d / "logs"

    def tearDown(self):
        self.dir.cleanup()

    def outcome(self, behaviour: str, timeout: float = 30.0) -> tpr.TestOutcome:
        exe = fake_libtest(self.d, "t", {"one": behaviour})
        b = tpr.Binary("p", "0.1.0", "t", "test", exe, str(self.d))
        return tpr.run_test(b, "one", {"FROB_X": "1"}, timeout, self.logs)

    def test_passing_test_gets_cargo_environment(self):
        os.environ["RUST_TEST_THREADS"] = "8"  # an inherited value must not widen a job slot
        try:
            self.assertEqual(self.outcome("env").status, "passed")
        finally:
            os.environ.pop("RUST_TEST_THREADS", None)

    def test_failing_test_names_its_panic(self):
        out = self.outcome("fail")
        self.assertEqual(out.status, "failed")
        self.assertIn("margin 0 is not > 0", out.panic)

    def test_killed_test_is_not_run_never_passed(self):
        # Negative control: the test prints a passing result, then its process is killed.
        out = self.outcome("kill")
        self.assertEqual(out.status, "not-run")
        self.assertIn("signal 9", out.reason)

    def test_hung_test_times_out_as_not_run(self):
        out = self.outcome("sleep", timeout=1.0)
        self.assertEqual(out.status, "not-run")
        self.assertIn("timed out", out.reason)

    def test_timeout_kill_survives_eperm_from_killpg(self):
        # macOS answers killpg with EPERM when the group holds a zombie; the leader is killed instead.
        real = tpr.os.killpg

        def refuse(pgid, sig):
            raise PermissionError(1, "Operation not permitted")

        tpr.os.killpg = refuse
        try:
            out = self.outcome("sleep", timeout=1.0)
        finally:
            tpr.os.killpg = real
        self.assertEqual(out.status, "not-run")
        self.assertIn("timed out", out.reason)

    def test_runner_error_in_one_test_is_that_test_not_run(self):
        real = tpr.run_test

        def broken(*_args):
            raise RuntimeError("boom")

        tpr.run_test = broken
        try:
            b = tpr.Binary("p", "0.1.0", "t", "test", "/nonexistent", str(self.d))
            out = tpr.run_test_guarded(b, "one", {}, 1.0, self.logs)
        finally:
            tpr.run_test = real
        self.assertEqual((out.status, out.reason), ("not-run", "runner error: RuntimeError: boom"))

    def test_exit_without_result_line_is_not_run(self):
        self.assertEqual(self.outcome("silent").status, "not-run")

    def test_nonzero_exit_after_ok_result_is_failed(self):
        out = self.outcome("ok-exit1")
        self.assertEqual(out.status, "failed")
        self.assertFalse(out.known_matchable)

    def test_wrong_passing_name_is_not_run_never_passed(self):
        # Counterexample #1 (MistyBirch #55286): --exact wanted prints only `test different_test ... ok`.
        out = self.outcome("wrong-ok")
        self.assertEqual(out.status, "not-run")
        self.assertIn("different_test", out.reason)

    def test_wrong_failing_name_is_not_run_never_known_matchable(self):
        # Counterexample #2 (MistyBirch #55286): --exact wanted prints only `test different_test ... FAILED`.
        out = self.outcome("wrong-fail")
        self.assertEqual(out.status, "not-run")
        self.assertFalse(out.known_matchable)
        self.assertIn("different_test", out.reason)

    def test_failing_output_with_non_101_exit_is_not_known_matchable(self):
        for beh in ("fail-exit0", "fail-exit1"):
            out = self.outcome(beh)
            self.assertEqual(out.status, "failed", beh)
            self.assertFalse(out.known_matchable, beh)

    def test_split_output_for_wanted_test_passes(self):
        # AmberForest #55310: 280 real tests print past capture between `... ` and `ok`.
        self.assertEqual(self.outcome("split-ok").status, "passed")

    def test_split_output_for_wrong_name_is_not_run(self):
        bad = self.outcome("split-wrong-ok")
        self.assertEqual(bad.status, "not-run")
        self.assertIn("different_test", bad.reason)

    def test_split_output_for_failing_test_keeps_name_and_panic(self):
        fail = self.outcome("split-fail")
        self.assertEqual(fail.status, "failed")
        self.assertTrue(fail.known_matchable)
        self.assertIn("margin 0 is not > 0", fail.panic)

    def test_should_panic_suffix_is_recognized(self):
        ok_out = self.outcome("should-panic-ok")
        self.assertEqual(ok_out.status, "passed")
        fail_out = self.outcome("should-panic-fail")
        self.assertEqual(fail_out.status, "failed")
        self.assertTrue(fail_out.known_matchable)

    def test_a_name_that_runs_nothing_is_not_run(self):
        out = self.outcome("nothing")
        self.assertEqual((out.status, out.reason), ("not-run", "ran no test"))

    def test_harness_false_program_is_judged_by_exit_status(self):
        for body, want in (("exit 0\n", "passed"), ("echo broken\nexit 1\n", "failed"), ("kill -9 $$\n", "not-run")):
            b = tpr.Binary("p", "0.1.0", "probe", "test", program(self.d, "probe", body), str(self.d), harness=False)
            self.assertEqual(tpr.plan_binary(b, {}).tests, [""])
            self.assertEqual(tpr.run_test(b, "", {}, 30.0, self.logs).status, want, body)

    def test_listing_skips_ignored_tests(self):
        exe = fake_libtest(self.d, "t", {"a": "ok", "b": "ok"}, ignored=("slow",))
        plan = tpr.plan_binary(tpr.Binary("p", "0.1.0", "t", "test", exe, str(self.d)), {})
        self.assertEqual((plan.tests, plan.ignored, plan.reason), (["a", "b"], ["slow"], ""))

    def test_failed_listing_runs_nothing(self):
        exe = fake_libtest(self.d, "t", {"a": "ok"}, list_rc=3)
        plan = tpr.plan_binary(tpr.Binary("p", "0.1.0", "t", "test", exe, str(self.d)), {})
        self.assertEqual(plan.tests, [])
        self.assertIn("exited 3", plan.reason)

    def test_plan_binary_validates_terse_grammar_benchmarks_and_ignored_subset(self):
        # Valid tests + ignored test + benchmarks + ignored benchmark.
        good = program(
            self.d,
            "list_good",
            'if [ "$4" = --ignored ]; then\n'
            "  printf 'slow: test\\nslow_b: benchmark\\n'\n"
            "else\n"
            "  printf 'a: test\\nslow: test\\nfast_b: benchmark\\nslow_b: benchmark\\n'\n"
            "fi\n",
        )
        plan = tpr.plan_binary(tpr.Binary("p", "0.1.0", "good", "test", good, str(self.d)), {})
        self.assertEqual((plan.tests, plan.ignored, plan.benchmarks, plan.reason), (["a"], ["slow"], 2, ""))

        # Malformed --list, malformed --list --ignored, duplicate names, empty names, ignored outside listed.
        bad_bins = [
            ("help_on_list", "printf 'Usage: tool [OPTIONS]\\n'\n", "invalid --list output"),
            ("bench_typo", "printf 'big: bench\\n'\n", "invalid --list output"),
            ("empty_name", "printf ': test\\n'\n", "invalid --list output"),
            ("dup_name", "printf 'a: test\\na: test\\n'\n", "duplicate test name"),
            (
                "bad_ignored_line",
                'if [ "$4" = --ignored ]; then printf \'bad line\\n\'; else printf \'a: test\\n\'; fi\n',
                "invalid --list --ignored output",
            ),
            (
                "ignored_outside_listed",
                'if [ "$4" = --ignored ]; then printf \'ghost: test\\n\'; else printf \'a: test\\n\'; fi\n',
                "outside --list",
            ),
            (
                "ignored_bench_outside_listed",
                'if [ "$4" = --ignored ]; then printf \'ghost_b: benchmark\\n\'; else printf \'a: test\\n\'; fi\n',
                "outside --list",
            ),
        ]
        for name, body, needle in bad_bins:
            with self.subTest(case=name):
                exe = program(self.d, name, body)
                p = tpr.plan_binary(tpr.Binary("p", "0.1.0", name, "test", exe, str(self.d)), {})
                self.assertEqual(p.tests, [])
                self.assertIn(needle, p.reason)


class EndToEnd(unittest.TestCase):
    """The runner's exit status over a whole artifact list, with a known list."""

    def setUp(self):
        self.dir = tempfile.TemporaryDirectory()
        self.d = Path(self.dir.name)
        good = fake_libtest(self.d, "good", {"a": "ok", "b": "ok"}, ignored=("c",))
        bad = fake_libtest(self.d, "bad", {"good": "ok", "bad_margin": "fail"})
        slow = fake_libtest(self.d, "slow", {"s": "sleep"})
        self.artifacts = self.d / "a.json"
        self.artifacts.write_text("\n".join([
            artifact("p", "good", "test", good, str(self.d)),
            artifact("p", "bad", "test", bad, str(self.d)),
            artifact("p", "slow", "test", slow, str(self.d)),
            json.dumps({"reason": "build-finished", "success": True}),
        ]) + "\n")

    def tearDown(self):
        self.dir.cleanup()

    def run_runner(self, known: str, timeout: str = "20") -> subprocess.CompletedProcess:
        kp = self.d / "known"
        kp.write_text(known)
        return subprocess.run([sys.executable, str(RUNNER), "--artifacts", str(self.artifacts), "--root",
                               str(self.d), "--known", str(kp), "--jobs", "2", "--timeout", timeout,
                               "--log-dir", str(self.d / "logs"), "--summary", str(self.d / "s.json")],
                              capture_output=True, text=True, timeout=120, check=False)

    def summary(self) -> dict:
        return json.loads((self.d / "s.json").read_text())

    def test_known_failure_and_skip_exit_zero(self):
        r = self.run_runner("known p/bad bad_margin frob-x-1 tracked\nskip p/slow sleeps\n")
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        s = self.summary()
        self.assertEqual((s["binaries_built"], s["binaries_run"], s["passed"], s["failed"], s["not_run"]), (3, 2, 1, 1, 1))
        self.assertEqual((s["tests_passed"], s["tests_failed"], s["tests_not_run"], s["tests_ignored"]), (3, 1, 0, 1))
        self.assertEqual(s["unexpected"], [])
        self.assertEqual(len(s["known_still_failing"]), 1)

    def test_unknown_failure_exits_one_and_names_the_test(self):
        r = self.run_runner("skip p/slow sleeps\n")
        self.assertEqual(r.returncode, 1)
        self.assertIn("FAILED p/bad bad_margin", r.stdout)
        self.assertIn("margin 0 is not > 0", r.stdout)

    def test_hung_test_is_named_as_not_run(self):
        r = self.run_runner("known p/bad bad_margin frob-x-1 tracked\n", timeout="1")
        self.assertEqual(r.returncode, 1)
        self.assertIn("NOT RUN p/slow s: timed out", r.stdout)
        self.assertEqual(self.summary()["not_run"], 1)

    def test_known_failure_that_passes_is_reported(self):
        r = self.run_runner("known p/good a frob-x-2 was failing\nknown p/bad bad_margin frob-x-1 tracked\nskip p/slow sleeps\n")
        self.assertEqual(r.returncode, 1)
        self.assertIn("KNOWN FAILURE NOW PASSES p/good a", r.stdout)

    def test_known_failure_the_binary_no_longer_lists_is_reported(self):
        r = self.run_runner("known p/bad gone frob-x-3 renamed\nknown p/bad bad_margin frob-x-1 tracked\n"
                            "known p/good c frob-x-4 ignored now\nskip p/slow sleeps\n")
        self.assertEqual(r.returncode, 1)
        self.assertIn("KNOWN LIST names p/bad gone, but the binary does not list it", r.stdout)
        self.assertIn("KNOWN LIST names p/good c, but the binary marks it ignored", r.stdout)

    def test_sigterm_kills_running_tests_and_starts_no_more(self):
        # Two sleepers fill both job slots and record their pids; a third would start after them.
        pids = self.d / "pids"
        sleeper = program(self.d, "sleeper", f'''if [ "$1" = --list ]; then
  [ "$4" = --ignored ] && exit 0
  printf 's1: test\\ns2: test\\ns3: test\\n'; exit 0
fi
echo $$ >> {pids}
sleep 60
''')
        self.artifacts.write_text(artifact("p", "sleeper", "test", sleeper, str(self.d)) + "\n"
                                  + json.dumps({"reason": "build-finished", "success": True}) + "\n")
        runner = subprocess.Popen([sys.executable, str(RUNNER), "--artifacts", str(self.artifacts), "--root",
                                   str(self.d), "--known", "/dev/null", "--jobs", "2", "--timeout", "120",
                                   "--log-dir", str(self.d / "logs"), "--summary", str(self.d / "s.json")],
                                  stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True)
        deadline = time.monotonic() + 30
        while time.monotonic() < deadline and (not pids.exists() or len(pids.read_text().split()) < 2):
            time.sleep(0.1)
        started = pids.read_text().split()
        self.assertEqual(len(started), 2, "both slots should be running a sleeper")
        runner.terminate()  # the runner only: each test sits in a process group of its own
        out, err = runner.communicate(timeout=30)
        self.assertEqual(runner.returncode, 2, out + err)
        self.assertIn("stopped by signal 15", err)
        time.sleep(0.5)
        for pid in started:
            with self.assertRaises(ProcessLookupError, msg=f"test process {pid} outlived the runner"):
                os.kill(int(pid), 0)
        self.assertEqual(len(pids.read_text().split()), 2, "a test started after the signal")
        s = self.summary()
        self.assertEqual((s["tests_passed"], s["tests_not_run"]), (0, 3))

    def test_truncated_capture_and_missing_executables_are_refused(self):
        whole = self.artifacts.read_text()
        self.artifacts.write_text(whole[: whole.rindex('"executable"')])  # cut inside the last record
        r = self.run_runner("skip p/slow sleeps\n")
        self.assertEqual(r.returncode, 2, r.stdout + r.stderr)
        self.assertIn("not complete JSON", r.stderr)
        self.artifacts.write_text(whole.replace(str(self.d / "good"), str(self.d / "gone")))
        r = self.run_runner("skip p/slow sleeps\n")
        self.assertEqual(r.returncode, 2, r.stdout + r.stderr)
        self.assertIn("not on this machine", r.stderr)

    def test_jobs_above_envelope_refused(self):
        r = subprocess.run([sys.executable, str(RUNNER), "--artifacts", str(self.artifacts), "--root", str(self.d),
                            "--jobs", "9", "--log-dir", str(self.d / "logs")], capture_output=True, text=True,
                           timeout=60, check=False)
        self.assertEqual(r.returncode, 2)

    def test_alone_tests_start_after_parallel_tests_and_one_at_a_time(self):
        events = self.d / "events.log"
        active = self.d / "active"
        active.mkdir()
        # Parallel tests hold a marker while running; alone tests fail if ANY marker exists when they start.
        par = program(self.d, "par", f'''if [ "$1" = --list ]; then
  [ "$4" = --ignored ] && exit 0
  printf 'p1: test\\np2: test\\n'; exit 0
fi
[ "$1" = --exact ] || exit 64
t="$2"
: > "{active}/$t"
printf 'start:%s\\n' "$t" >> "{events}"
sleep 0.3
printf 'end:%s\\n' "$t" >> "{events}"
rm -f "{active}/$t"
cat <<EOF
running 1 test
test $t ... ok

test result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 1 filtered out; finished in 0.30s
EOF
''')
        solo = program(self.d, "solo", f'''if [ "$1" = --list ]; then
  [ "$4" = --ignored ] && exit 0
  printf 'a1: test\\na2: test\\n'; exit 0
fi
[ "$1" = --exact ] || exit 64
t="$2"
if [ -n "$(ls -A "{active}")" ]; then
  cat <<EOF
running 1 test
test $t ... FAILED

failures:

---- $t stdout ----

thread '$t' panicked at crates/x/tests/t.rs:10:5:
concurrent test still active: $(ls -A "{active}" | tr '\\n' ' ')

failures:
    $t

test result: FAILED. 0 passed; 1 failed; 0 ignored; 0 measured; 1 filtered out; finished in 0.00s
EOF
  exit 101
fi
: > "{active}/$t"
printf 'start:%s\\n' "$t" >> "{events}"
sleep 0.2
printf 'end:%s\\n' "$t" >> "{events}"
rm -f "{active}/$t"
cat <<EOF
running 1 test
test $t ... ok

test result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 1 filtered out; finished in 0.20s
EOF
''')
        self.artifacts.write_text("\n".join([
            artifact("p", "par", "test", par, str(self.d)),
            artifact("p", "solo", "test", solo, str(self.d)),
            json.dumps({"reason": "build-finished", "success": True}),
        ]) + "\n")
        r = self.run_runner("alone p/solo a1 timing budget\nalone p/solo a2 timing budget\n")
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        log = events.read_text().splitlines()
        self.assertEqual(len(log), 8, log)
        # Both parallel tests must finish before either alone test starts.
        last_par_end = max(log.index("end:p1"), log.index("end:p2"))
        first_solo_start = min(log.index("start:a1"), log.index("start:a2"))
        self.assertLess(last_par_end, first_solo_start, log)
        # Alone tests must run one at a time (no overlap between a1 and a2).
        a1_s, a1_e = log.index("start:a1"), log.index("end:a1")
        a2_s, a2_e = log.index("start:a2"), log.index("end:a2")
        self.assertTrue(a1_e < a2_s or a2_e < a1_s, log)
        s = self.summary()
        self.assertEqual((s["tests_passed"], s["tests_failed"], s["tests_not_run"]), (4, 0, 0))
        self.assertEqual(
            s["alone"],
            ["p/solo a1: timing budget", "p/solo a2: timing budget"],
        )
        self.assertIn("ran alone p/solo a1: timing budget", r.stdout)

    def test_alone_stale_and_failing_controls(self):
        # Negative control 1: an alone test that fails still fails the run.
        r_fail = self.run_runner("alone p/bad bad_margin timing budget\nskip p/slow sleeps\n")
        self.assertEqual(r_fail.returncode, 1)
        self.assertIn("FAILED p/bad bad_margin", r_fail.stdout)
        # Negative control 2: stale alone entries (missing test, ignored test, skipped binary, absent binary).
        r_stale = self.run_runner(
            "known p/bad bad_margin frob-x-1 tracked\n"
            "skip p/slow sleeps\n"
            "alone p/bad missing_test stale\n"
            "alone p/good c ignored test\n"
            "alone p/slow s also skipped\n"
            "alone p/nope x missing bin\n"
        )
        self.assertEqual(r_stale.returncode, 1)
        for needle in (
            "KNOWN LIST alone names p/bad missing_test, but the binary does not list it",
            "KNOWN LIST alone names p/good c, but the binary marks it ignored",
            "KNOWN LIST alone names p/slow, which is also skipped",
            "KNOWN LIST alone names p/nope, which the build did not produce",
        ):
            self.assertIn(needle, r_stale.stdout)

    def test_counterexample_1_wrong_passing_name_exits_one(self):
        # Counterexample #1 (MistyBirch #55286): --exact wanted prints only `test different_test ... ok`.
        wrong_ok_bin = fake_libtest(self.d, "wrong_ok", {"wanted": "wrong-ok"})
        self.artifacts.write_text(
            artifact("p", "wrong_ok", "test", wrong_ok_bin, str(self.d))
            + "\n"
            + json.dumps({"reason": "build-finished", "success": True})
            + "\n"
        )
        r = self.run_runner("")
        self.assertEqual(r.returncode, 1, r.stdout + r.stderr)
        self.assertIn("NOT RUN p/wrong_ok wanted", r.stdout)
        self.assertEqual(self.summary()["tests_passed"], 0)

    def test_counterexample_2_known_wrong_failing_name_exits_one(self):
        # Counterexample #2 (MistyBirch #55286): known wanted prints only `test different_test ... FAILED`.
        wrong_fail_bin = fake_libtest(self.d, "wrong_fail", {"wanted": "wrong-fail"})
        self.artifacts.write_text(
            artifact("p", "wrong_fail", "test", wrong_fail_bin, str(self.d))
            + "\n"
            + json.dumps({"reason": "build-finished", "success": True})
            + "\n"
        )
        r = self.run_runner("known p/wrong_fail wanted frob-x-1 tracked\n")
        self.assertEqual(r.returncode, 1, r.stdout + r.stderr)
        self.assertIn("NOT RUN p/wrong_fail wanted", r.stdout)
        self.assertEqual(self.summary()["known_still_failing"], [])

    def test_counterexample_3_known_ok_then_exit1_exits_one(self):
        # Counterexample #3 (MistyBirch #55286): known wanted prints `test wanted ... ok` and then exits 1.
        ok_exit1_bin = fake_libtest(self.d, "ok_exit1", {"wanted": "ok-exit1"})
        self.artifacts.write_text(
            artifact("p", "ok_exit1", "test", ok_exit1_bin, str(self.d))
            + "\n"
            + json.dumps({"reason": "build-finished", "success": True})
            + "\n"
        )
        r = self.run_runner("known p/ok_exit1 wanted frob-x-1 tracked\n")
        self.assertEqual(r.returncode, 1, r.stdout + r.stderr)
        self.assertIn("FAILED p/ok_exit1 wanted: exited 1 after its test passed", r.stdout)
        self.assertEqual(self.summary()["known_still_failing"], [])

    def test_counterexample_4_skip_cannot_hide_known_entry(self):
        # Counterexample #4 (MistyBirch #55286): a skipped binary cannot hide a known entry for that binary.
        slow_bin = fake_libtest(self.d, "slow", {"s": "sleep"})
        self.artifacts.write_text(
            artifact("p", "slow", "test", slow_bin, str(self.d))
            + "\n"
            + json.dumps({"reason": "build-finished", "success": True})
            + "\n"
        )
        r = self.run_runner("skip p/slow sleeps\nknown p/slow s frob-x-1 hidden\n")
        self.assertEqual(r.returncode, 1, r.stdout + r.stderr)
        self.assertIn("KNOWN LIST known names p/slow, which is also skipped", r.stdout)

    def tier_artifacts(self, body: str) -> None:
        """A build of one libtest binary and one tier program (harness = false)."""
        (self.d / "Cargo.toml").write_text('[package]\nname = "p"\n\n[[test]]\nname = "tier"\nharness = false\n')
        good = fake_libtest(self.d, "good", {"a": "ok"})
        tier = program(self.d, "tier", body)
        self.artifacts.write_text("\n".join([
            artifact("p", "good", "test", good, str(self.d)),
            artifact("p", "tier", "test", tier, str(self.d)),
            json.dumps({"reason": "build-finished", "success": True}),
        ]) + "\n")

    def test_rows_program_runs_with_entries_only_and_says_so(self):
        self.tier_artifacts('[ "$#" = 1 ] && [ "$1" = --entries-only ] || exit 9\necho "entries only: pass=3 fail=0"\n')
        r = self.run_runner("rows p/tier controls build mutants\n")
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        self.assertIn("rows only, no control ran: p/tier: controls build mutants", r.stdout)
        self.assertEqual(self.summary()["rows_only"], ["p/tier: controls build mutants"])
        self.assertEqual(self.summary()["binaries_run"], 2)
        # Without the line the program is started plainly, which this one refuses.
        self.assertEqual(self.run_runner("").returncode, 1)

    def test_a_red_row_fails_the_run_and_is_printed(self):
        self.tier_artifacts('echo "entries only: pass=2 fail=1"\necho "  entry g::row [host]: controls-mismatch"\nexit 101\n')
        r = self.run_runner("rows p/tier controls build mutants\n")
        self.assertEqual(r.returncode, 1, r.stdout + r.stderr)
        self.assertIn("FAILED p/tier: exited 101: entry g::row [host]: controls-mismatch", r.stdout)

    def test_rows_line_must_name_a_built_tier_program_that_is_not_skipped(self):
        self.tier_artifacts("exit 0\n")
        r = self.run_runner("rows p/tier x\nskip p/tier y\nrows p/good z\nrows p/gone z\n")
        self.assertEqual(r.returncode, 1, r.stdout + r.stderr)
        for want in ("KNOWN LIST rows names p/tier, which is also skipped",
                     "KNOWN LIST rows names p/good, which is not a tier program",
                     "KNOWN LIST rows names p/gone, which the build did not produce"):
            self.assertIn(want, r.stdout)

    def test_skip_for_unbuilt_binary_exits_one(self):
        # AmberForest #55306 item 3: a skip naming a binary absent from the build is refused.
        good_bin = fake_libtest(self.d, "good", {"a": "ok"})
        self.artifacts.write_text(
            artifact("p", "good", "test", good_bin, str(self.d))
            + "\n"
            + json.dumps({"reason": "build-finished", "success": True})
            + "\n"
        )
        r = self.run_runner("skip p/missing_bin never built\n")
        self.assertEqual(r.returncode, 1, r.stdout + r.stderr)
        self.assertIn("KNOWN LIST skip names p/missing_bin, which the build did not produce", r.stdout)

    def test_same_named_bin_and_test_targets_keep_distinct_status_and_logs(self):
        # Negative control: a failing bin target and a passing integration test sharing the same
        # target name must never overwrite each other's status or logs.
        bin_fail = fake_libtest(self.d, "cli_bin", {"smoke": "fail"})
        test_ok = fake_libtest(self.d, "cli_test", {"smoke": "ok"})
        self.artifacts.write_text("\n".join([
            artifact("p", "cli", "bin", bin_fail, str(self.d)),
            artifact("p", "cli", "test", test_ok, str(self.d)),
            json.dumps({"reason": "build-finished", "success": True}),
        ]) + "\n")
        r = self.run_runner("")
        self.assertEqual(r.returncode, 1, r.stdout + r.stderr)
        self.assertIn("FAILED p/bin:cli smoke", r.stdout)
        s = self.summary()
        self.assertEqual((s["binaries_built"], s["binaries_run"], s["passed"], s["failed"]), (2, 2, 1, 1))
        self.assertEqual((s["tests_passed"], s["tests_failed"]), (1, 1))

    def test_known_non_101_failure_exit_is_not_excused(self):
        # AmberForest #55306 item 2: known failure requires exit 101.
        bad_rc_bin = fake_libtest(self.d, "bad_rc", {"wanted": "fail-exit1"})
        self.artifacts.write_text(
            artifact("p", "bad_rc", "test", bad_rc_bin, str(self.d))
            + "\n"
            + json.dumps({"reason": "build-finished", "success": True})
            + "\n"
        )
        r = self.run_runner("known p/bad_rc wanted frob-x-1 tracked\n")
        self.assertEqual(r.returncode, 1, r.stdout + r.stderr)
        self.assertIn("FAILED p/bad_rc wanted", r.stdout)
        self.assertEqual(self.summary()["known_still_failing"], [])

    def test_empty_and_all_ignored_binaries_are_not_run_and_coexist_with_tests(self):
        good = fake_libtest(self.d, "good_mix", {"ok1": "ok"}, ignored=("ign0",))
        empty_lib = fake_libtest(self.d, "empty_lib", {})
        empty_bin = fake_libtest(self.d, "empty_bin", {})
        gated_test = fake_libtest(self.d, "gated_test", {})
        all_ignored = fake_libtest(self.d, "all_ign", {}, ignored=("ign1", "ign2"))
        bench_only = program(
            self.d,
            "bench_only",
            'if [ "$4" = --ignored ]; then exit 0; fi\nprintf \'big: benchmark\\n\'\n',
        )
        self.artifacts.write_text("\n".join([
            artifact("p", "good_mix", "test", good, str(self.d)),
            artifact("p", "p", "lib", empty_lib, str(self.d)),
            artifact("p", "tool", "bin", empty_bin, str(self.d)),
            artifact("p", "gated", "test", gated_test, str(self.d)),
            artifact("p", "all_ign", "test", all_ignored, str(self.d)),
            artifact("p", "bench_only", "test", bench_only, str(self.d)),
            json.dumps({"reason": "build-finished", "success": True}),
        ]) + "\n")

        # Coexisting empty lib/bin/feature-gated/benchmark-only/all-ignored binaries exit 0,
        # never count as passed or executed, preserve tests_ignored, and surface honest reasons.
        r = self.run_runner("")
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        s = self.summary()
        self.assertEqual(
            (s["binaries_built"], s["binaries_run"], s["passed"], s["failed"], s["not_run"]),
            (6, 1, 1, 0, 5),
        )
        self.assertEqual(
            (s["tests_passed"], s["tests_failed"], s["tests_not_run"], s["tests_ignored"]),
            (1, 0, 0, 3),
        )
        self.assertEqual(s["skipped"], [])
        self.assertEqual(s["unexpected"], [])
        for line in (
            "not run p/lib: no tests",
            "not run p/bin:tool: no tests",
            "not run p/gated: no tests",
            "not run p/all_ign: all 2 tests ignored",
            "not run p/bench_only: no tests (1 benchmark)",
        ):
            self.assertIn(line, r.stdout)

        # Known, alone, and rows staleness checks still enforce on empty and all-ignored binaries.
        r_stale = self.run_runner(
            "known p/gated vanished frob-x-1 cfg gated\n"
            "known p/all_ign ign1 frob-x-2 now ignored\n"
            "alone p/lib gone timing\n"
            "alone p/all_ign ign2 timing\n"
            "rows p/gated not a tier\n"
        )
        self.assertEqual(r_stale.returncode, 1, r_stale.stdout + r_stale.stderr)
        for needle in (
            "KNOWN LIST names p/gated vanished, but the binary does not list it",
            "KNOWN LIST names p/all_ign ign1, but the binary marks it ignored",
            "KNOWN LIST alone names p/lib gone, but the binary does not list it",
            "KNOWN LIST alone names p/all_ign ign2, but the binary marks it ignored",
            "KNOWN LIST rows names p/gated, which is not a tier program",
        ):
            self.assertIn(needle, r_stale.stdout)

    def test_zero_executed_tests_selection_fails_closed(self):
        empty_lib = fake_libtest(self.d, "only_empty_lib", {})
        empty_bin = fake_libtest(self.d, "only_empty_bin", {})
        all_ign = fake_libtest(self.d, "only_all_ign", {}, ignored=("i1", "i2"))
        bench_only = program(
            self.d,
            "only_bench",
            'if [ "$4" = --ignored ]; then exit 0; fi\nprintf \'b: benchmark\\n\'\n',
        )
        good = fake_libtest(self.d, "only_good", {"a": "ok"})
        done = json.dumps({"reason": "build-finished", "success": True})
        cases = [
            (
                "only_empty_lib_and_bin",
                [artifact("p", "p", "lib", empty_lib, str(self.d)),
                 artifact("p", "tool", "bin", empty_bin, str(self.d)), done],
                "",
                (2, 0, 0, 0, 2, 0),
            ),
            (
                "only_all_ignored",
                [artifact("p", "ign", "test", all_ign, str(self.d)), done],
                "",
                (1, 0, 0, 0, 1, 2),
            ),
            (
                "only_benchmark_binary",
                [artifact("p", "b", "test", bench_only, str(self.d)), done],
                "",
                (1, 0, 0, 0, 1, 0),
            ),
            (
                "all_binaries_skipped",
                [artifact("p", "good", "test", good, str(self.d)), done],
                "skip p/good skipped everything\n",
                (1, 0, 0, 0, 1, 0),
            ),
        ]
        for label, lines, known_txt, want in cases:
            with self.subTest(case=label):
                self.artifacts.write_text("\n".join(lines) + "\n")
                r = self.run_runner(known_txt)
                self.assertEqual(r.returncode, 1, r.stdout + r.stderr)
                self.assertIn("NO TESTS RAN: selection executed zero tests", r.stdout)
                s = self.summary()
                self.assertEqual(
                    (s["binaries_built"], s["binaries_run"], s["passed"], s["failed"], s["not_run"],
                     s["tests_ignored"]),
                    want,
                )
                self.assertIn("NO TESTS RAN: selection executed zero tests", s["unexpected"])

    def test_malformed_list_duplicates_and_unknown_ignored_fail_closed_end_to_end(self):
        good = fake_libtest(self.d, "good_e2e", {"ok1": "ok"})
        done = json.dumps({"reason": "build-finished", "success": True})
        bad_cases = [
            ("garbage_help", "printf 'Usage: broken [OPTIONS]\\n'\n", "invalid --list output"),
            ("bench_suffix", "printf 'b: bench\\n'\n", "invalid --list output"),
            ("empty_name", "printf ': test\\n'\n", "invalid --list output"),
            ("duplicate_test", "printf 'dup: test\\ndup: test\\n'\n", "duplicate test name"),
            (
                "ignored_outside_listed",
                'if [ "$4" = --ignored ]; then printf \'ghost: test\\n\'; else printf \'a: test\\n\'; fi\n',
                "outside --list",
            ),
        ]
        for label, body, needle in bad_cases:
            with self.subTest(case=label):
                bad_exe = program(self.d, f"bad_{label}", body)
                self.artifacts.write_text("\n".join([
                    artifact("p", "good", "test", good, str(self.d)),
                    artifact("p", label, "test", bad_exe, str(self.d)),
                    done,
                ]) + "\n")
                r = self.run_runner("")
                self.assertEqual(r.returncode, 1, r.stdout + r.stderr)
                self.assertIn(f"NOT RUN p/{label}:", r.stdout)
                self.assertIn(needle, r.stdout)
                s = self.summary()
                self.assertEqual((s["binaries_built"], s["passed"], s["not_run"]), (2, 1, 1))
                self.assertTrue(any(f"NOT RUN p/{label}:" in u and needle in u for u in s["unexpected"]))

    def test_missing_duplicate_and_unplanned_outcomes_fail_closed(self):
        b = tpr.Binary("p", "0.1.0", "suite", "test", "/bin/true", str(self.d))
        ok_b = tpr.Binary("p", "0.1.0", "ok", "test", "/bin/true", str(self.d))
        empty_b = tpr.Binary("p", "0.1.0", "empty", "test", "/bin/true", str(self.d))
        other = tpr.Binary("p", "0.1.0", "unplanned", "test", "/bin/true", str(self.d))
        plan = tpr.Plan(b, tests=["a", "b"])

        def counts(outs: list[tpr.TestOutcome]) -> tuple[int, int, int]:
            return (
                sum(1 for o in outs if o.status == "passed"),
                sum(1 for o in outs if o.status == "failed"),
                sum(1 for o in outs if o.status == "not-run"),
            )

        # 1. Partially missing binary: exact 1 passed + 1 not-run, binary counted as run.
        unexpected: list[str] = []
        status, empty, _still, _now, norm, ran = tpr._evaluate_run(
            [plan], [tpr.TestOutcome(b, "a", "passed")], {}, {}, {}, {}, unexpected, None
        )
        self.assertEqual((status["p/suite"], empty, ran, counts(norm)), ("not-run", [], 1, (1, 0, 1)))
        self.assertIn("NOT RUN p/suite b: missing test outcome", unexpected)

        # 2. Wholly missing binary is never counted in binaries_run (alone and alongside a passing binary).
        unexpected_w: list[str] = []
        status_w, _e_w, _s_w, _n_w, norm_w, ran_w = tpr._evaluate_run(
            [plan], [], {}, {}, {}, {}, unexpected_w, None
        )
        self.assertEqual((status_w["p/suite"], ran_w, counts(norm_w)), ("not-run", 0, (0, 0, 2)))
        self.assertIn("NOT RUN p/suite a: missing test outcome", unexpected_w)
        self.assertIn("NOT RUN p/suite b: missing test outcome", unexpected_w)
        self.assertIn("NO TESTS RAN: selection executed zero tests", unexpected_w)

        unexpected_mix: list[str] = []
        status_mix, _e_m, _s_m, _n_m, norm_mix, ran_mix = tpr._evaluate_run(
            [tpr.Plan(ok_b, tests=["ok1"]), plan],
            [tpr.TestOutcome(ok_b, "ok1", "passed")],
            {}, {}, {}, {}, unexpected_mix, None,
        )
        self.assertEqual(status_mix, {"p/ok": "passed", "p/suite": "not-run"})
        self.assertEqual((ran_mix, counts(norm_mix)), (1, (1, 0, 2)))
        self.assertFalse(any("NO TESTS RAN" in u for u in unexpected_mix), unexpected_mix)

        # 3. Duplicate passed and unplanned passed outcomes never inflate tests_passed.
        unexpected2: list[str] = []
        status2, _empty2, _still2, _now2, norm2, ran2 = tpr._evaluate_run(
            [plan],
            [
                tpr.TestOutcome(b, "a", "passed"),
                tpr.TestOutcome(b, "a", "passed"),
                tpr.TestOutcome(b, "b", "passed"),
                tpr.TestOutcome(b, "ghost", "passed"),
                tpr.TestOutcome(other, "x", "passed"),
            ],
            {}, {}, {}, {}, unexpected2, None,
        )
        self.assertEqual((status2["p/suite"], ran2, len(norm2), counts(norm2)), ("not-run", 1, 2, (1, 0, 1)))
        self.assertIn("NOT RUN p/suite a: duplicate outcomes (2)", unexpected2)
        self.assertIn("NOT RUN p/suite ghost: outcome reported for unplanned test", unexpected2)
        self.assertIn("NOT RUN p/unplanned x: outcome reported for unplanned binary", unexpected2)

        # 4. Duplicate and unplanned observed failures preserve actual failure details without inflating counts.
        unexpected3: list[str] = []
        status3, _e3, _s3, _n3, norm3, ran3 = tpr._evaluate_run(
            [plan],
            [
                tpr.TestOutcome(b, "a", "passed"),
                tpr.TestOutcome(b, "a", "failed", panic="dup_boom"),
                tpr.TestOutcome(b, "b", "passed"),
                tpr.TestOutcome(b, "ghost", "failed", reason="exited 1", panic="ghost_boom"),
                tpr.TestOutcome(other, "x", "failed", panic="unplanned_bin_boom"),
            ],
            {}, {}, {}, {}, unexpected3, None,
        )
        self.assertEqual((status3["p/suite"], ran3, len(norm3), counts(norm3)), ("not-run", 1, 2, (1, 0, 1)))
        self.assertIn("NOT RUN p/suite a: duplicate outcomes (2)", unexpected3)
        self.assertIn("FAILED p/suite a (duplicate outcome): dup_boom", unexpected3)
        self.assertIn("FAILED p/suite ghost (unplanned test): exited 1: ghost_boom", unexpected3)
        self.assertIn("FAILED p/unplanned x (unplanned binary): unplanned_bin_boom", unexpected3)

        # 5. Real failure alongside missing planned test preserves failed status and both diagnostics.
        unexpected4: list[str] = []
        status4, _e4, _s4, _n4, norm4, ran4 = tpr._evaluate_run(
            [plan],
            [tpr.TestOutcome(b, "a", "failed", panic="real_boom")],
            {}, {}, {}, {}, unexpected4, None,
        )
        self.assertEqual((status4["p/suite"], ran4, counts(norm4)), ("failed", 1, (0, 1, 1)))
        self.assertIn("FAILED p/suite a: real_boom", unexpected4)
        self.assertIn("NOT RUN p/suite b: missing test outcome", unexpected4)

        # 6. Outcomes arriving for an empty binary are omitted from counts and reported with failure detail.
        unexpected5: list[str] = []
        status5, empty5, _s5, _n5, norm5, ran5 = tpr._evaluate_run(
            [tpr.Plan(empty_b, tests=[])],
            [
                tpr.TestOutcome(empty_b, "stray_ok", "passed"),
                tpr.TestOutcome(empty_b, "stray_fail", "failed", panic="empty_boom"),
            ],
            {}, {}, {}, {}, unexpected5, None,
        )
        self.assertEqual((status5["p/empty"], empty5, ran5, counts(norm5)), ("not-run", ["p/empty: no tests"], 0, (0, 0, 0)))
        self.assertIn("FAILED p/empty stray_fail (empty binary): empty_boom", unexpected5)
        self.assertIn("NO TESTS RAN: selection executed zero tests", unexpected5)

    def test_wrapper_path_handles_empty_coexistence_and_rejects_zero_executed_selection(self):
        # Exercises real scripts/test_product.sh -> test_product_run.py path without builds.
        good = fake_libtest(self.d, "wrap_good", {"ok1": "ok"})
        empty_lib = fake_libtest(self.d, "wrap_empty_lib", {})
        done = json.dumps({"reason": "build-finished", "success": True})
        env = dict(
            os.environ,
            CARGO_TARGET_DIR=str(self.d / "wrap_target"),
            FROB_PLANTED_TARGET_DIR=str(self.d / "wrap_planted"),
        )
        wrap_logs = self.d / "wrap_logs"

        # 1. Mixed empty lib + passing test binary exits 0 and never counts empty lib as passed/run.
        mixed_art = self.d / "mixed.json"
        mixed_art.write_text("\n".join([
            artifact("p", "p", "lib", empty_lib, str(self.d)),
            artifact("p", "good", "test", good, str(self.d)),
            done,
        ]) + "\n")
        p_ok = subprocess.run(
            ["bash", str(LIB_DIR.parent / "test_product.sh"), "--root", str(self.d),
             "--artifacts", str(mixed_art), "--known", os.devnull, "--jobs", "1",
             "--log-dir", str(wrap_logs)],
            capture_output=True, stdin=subprocess.DEVNULL, text=True, timeout=45, env=env, check=False,
        )
        self.assertEqual(p_ok.returncode, 0, p_ok.stdout + p_ok.stderr)
        self.assertIn("not run p/lib: no tests", p_ok.stdout)
        s_ok = json.loads((wrap_logs / "summary.json").read_bytes())
        self.assertEqual((s_ok["binaries_built"], s_ok["binaries_run"], s_ok["passed"], s_ok["not_run"]), (2, 1, 1, 1))

        # 2. Empty-only selection on the same reused log-dir fails closed and replaces prior green summary.
        empty_art = self.d / "empty_only.json"
        empty_art.write_text("\n".join([artifact("p", "p", "lib", empty_lib, str(self.d)), done]) + "\n")
        p_fail = subprocess.run(
            ["bash", str(LIB_DIR.parent / "test_product.sh"), "--root", str(self.d),
             "--artifacts", str(empty_art), "--known", os.devnull, "--jobs", "1",
             "--log-dir", str(wrap_logs)],
            capture_output=True, stdin=subprocess.DEVNULL, text=True, timeout=45, env=env, check=False,
        )
        self.assertEqual(p_fail.returncode, 1, p_fail.stdout + p_fail.stderr)
        s_fail = json.loads((wrap_logs / "summary.json").read_bytes())
        self.assertEqual((s_fail["binaries_built"], s_fail["binaries_run"], s_fail["passed"], s_fail["not_run"]), (1, 0, 0, 1))
        self.assertIn("NO TESTS RAN: selection executed zero tests", s_fail["unexpected"])


class ReusedProductLogs(unittest.TestCase):
    """Drive both entry points against one small artifact list, without building anything."""

    def setUp(self):
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.d = Path(temp.name)
        self.logs = self.d / "logs"
        self.summary = self.logs / "summary.json"
        self.artifacts = self.d / "tests.json"
        exe = fake_libtest(self.d, "good", {"one": "ok"})
        self.artifacts.write_text(artifact("p", "good", "test", exe, str(self.d)) + "\n" +
                                  json.dumps({"reason": "build-finished", "success": True}) + "\n")

    def invoke(self, wrapper, known=os.devnull, *, jobs="1", timeout="15", artifacts=None, setup_error=False):
        cmd = (["bash", str(LIB_DIR.parent / "test_product.sh")] if wrapper else
               [sys.executable, "-B", str(RUNNER), "--summary", str(self.summary)])
        cmd += ["--root", str(self.d), "--jobs", jobs, "--timeout", timeout, "--log-dir", str(self.logs),
                "--artifacts", str(artifacts or self.artifacts), "--known", str(known)]
        env = dict(os.environ, CARGO_TARGET_DIR=str(self.d / "target"),
                   FROB_PLANTED_TARGET_DIR=str(self.d / ("target" if setup_error else "planted")))
        return subprocess.run(cmd, capture_output=True, stdin=subprocess.DEVNULL, text=True, timeout=45, env=env,
                              check=False)

    def green(self, wrapper):
        result = self.invoke(wrapper)
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
        summary = json.loads(self.summary.read_bytes())
        self.assertEqual(summary["schema"], "frob.test-product/1")
        self.assertEqual(summary["tests_passed"], 1)
        self.assertFalse(summary["unexpected"])

    def test_reused_logs_fail_closed_before_setup_and_validation(self):
        bad = self.d / "truncated"
        bad.write_text('{"reason":')
        malformed = self.d / "malformed.known"
        malformed.write_text("not a known entry\n")
        for wrapper in (False, True):
            cases = [{"known": self.d / "missing"}, {"known": malformed}, {"known": ""},
                     {"known": "-missing"},
                     {"artifacts": self.d / "missing"}, {"artifacts": bad}, {"artifacts": os.devnull},
                     {"jobs": "bad"}, {"jobs": "-x"}, {"jobs": "01"}, {"jobs": "+1"},
                     {"timeout": "bad"}, {"timeout": "nan"}, {"timeout": "-inf"}]
            if wrapper:
                cases.append({"setup_error": True})
            for case in cases:
                with self.subTest(wrapper=wrapper, case=case):
                    self.green(wrapper)
                    result = self.invoke(wrapper, **case)
                    self.assertEqual(result.returncode, 2, result.stdout + result.stderr)
                    summary = json.loads(self.summary.read_bytes())
                    self.assertEqual(summary["tests_passed"], 0)
                    self.assertTrue(summary["unexpected"])

    def test_stale_known_entry_still_fails_both_entry_points(self):
        known = self.d / "known"
        known.write_text("known p/good one frob-test once failing\n")
        for wrapper in (False, True):
            result = self.invoke(wrapper, known)
            self.assertEqual(result.returncode, 1, result.stdout + result.stderr)
            self.assertEqual(len(json.loads(self.summary.read_bytes())["known_now_passing"]), 1)

    def test_summary_must_not_replace_known_or_artifacts(self):
        self.logs.mkdir()
        self.summary.write_text("# caller input\n")
        for wrapper in (False, True):
            for arg in ("known", "artifacts"):
                result = self.invoke(wrapper, **{arg: self.summary})
                self.assertEqual(result.returncode, 2, result.stdout + result.stderr)
                self.assertEqual(self.summary.read_text(), "# caller input\n")

    def check_link(self, hard):
        self.logs.mkdir()
        unrelated = self.d / "preserve"
        unrelated.write_bytes(b"untouched")
        if hard:
            self.summary.hardlink_to(unrelated)
        else:
            self.summary.symlink_to(unrelated)
        for wrapper in (False, True):
            result = self.invoke(wrapper)
            self.assertEqual(result.returncode, 2, result.stdout + result.stderr)
            self.assertEqual(unrelated.read_bytes(), b"untouched")

    def test_summary_rejects_symlinks(self):
        self.check_link(False)

    def test_summary_rejects_hardlinks(self):
        self.check_link(True)

    def test_validate_before_build_with_default_and_explicit_known(self):
        # The colliding target directories make the build unreachable, even if
        # the earlier validation regresses. A typo must be diagnosed first.
        env = dict(os.environ, CARGO_TARGET_DIR=str(self.d), FROB_PLANTED_TARGET_DIR=str(self.d))
        for args, error in (([], "FROB_PLANTED_TARGET_DIR"),
                            (["--known", "missing.known"], "missing.known"),
                            (["--known", os.devnull], "FROB_PLANTED_TARGET_DIR")):
            with self.subTest(args=args):
                self.green(True)
                p = subprocess.run(
                    ["bash", str(LIB_DIR.parent / "test_product.sh"), "--root", str(self.d),
                     "--log-dir", str(self.logs), "--jobs", "1", *args],
                    cwd=self.d, env=env, stdin=subprocess.DEVNULL, capture_output=True, text=True, timeout=30,
                    check=False,
                )
                self.assertEqual(p.returncode, 2, p.stdout + p.stderr)
                self.assertIn(error, p.stderr)
                self.assertNotIn("building test binaries", p.stderr)
                summary = json.loads(self.summary.read_bytes())
                self.assertEqual(summary["tests_passed"], 0)
                self.assertTrue(summary["unexpected"])

    def test_individual_log_cannot_truncate_inputs(self):
        target = self.logs / "p__good" / "one.log"
        target.parent.mkdir(parents=True)
        for wrapper in (False, True):
            for arg, data in (("known", b"# user settings\n"), ("artifacts", self.artifacts.read_bytes())):
                with self.subTest(wrapper=wrapper, arg=arg):
                    target.write_bytes(data)
                    result = self.invoke(wrapper, **{arg: target})
                    self.assertEqual(target.read_bytes(), data)
                    self.assertNotEqual(result.returncode, 0, result.stdout + result.stderr)
                    self.assertTrue(json.loads(self.summary.read_bytes())["unexpected"])

    def test_cli_parse_errors_invalidate_stale_summary_without_clobbering_inputs(self):
        env = dict(os.environ, CARGO_TARGET_DIR=str(self.d / "target"),
                   FROB_PLANTED_TARGET_DIR=str(self.d / "planted"))
        for wrapper in (False, True):
            base = (["bash", str(LIB_DIR.parent / "test_product.sh")] if wrapper else
                    [sys.executable, "-B", str(RUNNER), "--summary", str(self.summary)])
            base += ["--root", str(self.d), "--artifacts", str(self.artifacts), "--jobs", "1",
                     "--log-dir", str(self.logs)]
            for extra in (["--known", os.devnull, "--bogus"], ["--known"]):
                with self.subTest(wrapper=wrapper, extra=extra):
                    self.green(wrapper)
                    p = subprocess.run([*base, *extra], capture_output=True, stdin=subprocess.DEVNULL,
                                       text=True, timeout=45, env=env, check=False)
                    self.assertEqual(p.returncode, 2, p.stdout + p.stderr)
                    summary = json.loads(self.summary.read_bytes())
                    self.assertEqual(summary["tests_passed"], 0)
                    self.assertTrue(summary["unexpected"])
            # --help must never modify an existing summary.
            with self.subTest(wrapper=wrapper, extra=["--help"]):
                self.green(wrapper)
                p = subprocess.run([*base, "--help"], capture_output=True, stdin=subprocess.DEVNULL,
                                   text=True, timeout=45, env=env, check=False)
                self.assertEqual(p.returncode, 2 if wrapper else 0, p.stdout + p.stderr)
                summary = json.loads(self.summary.read_bytes())
                self.assertEqual(summary["tests_passed"], 1)
                self.assertFalse(summary["unexpected"])
            # A parse error must still preserve a caller input that aliases summary.json.
            with self.subTest(wrapper=wrapper, extra="alias_with_parse_error"):
                alias_logs = self.d / f"alias_logs_{int(wrapper)}"
                alias_logs.mkdir()
                alias_sum = alias_logs / "summary.json"
                alias_sum.write_text("# caller input\n")
                cmd = (["bash", str(LIB_DIR.parent / "test_product.sh")] if wrapper else
                       [sys.executable, "-B", str(RUNNER), "--summary", str(alias_sum)])
                cmd += ["--root", str(self.d), "--artifacts", str(self.artifacts), "--log-dir", str(alias_logs),
                        "--known", str(alias_sum), "--bogus"]
                p = subprocess.run(cmd, capture_output=True, stdin=subprocess.DEVNULL,
                                   text=True, timeout=45, env=env, check=False)
                self.assertEqual(p.returncode, 2, p.stdout + p.stderr)
                self.assertEqual(alias_sum.read_text(), "# caller input\n")

    def test_symlink_log_dir_and_summary_parent_refused_without_clobbering_victim(self):
        env = dict(os.environ, CARGO_TARGET_DIR=str(self.d / "target"),
                   FROB_PLANTED_TARGET_DIR=str(self.d / "planted"))
        victim = self.d / "victim"
        victim.mkdir()
        victim_summary = victim / "summary.json"
        victim_artifacts = victim / "artifacts.json"
        victim_summary.write_text("KEEP_SUMMARY")
        victim_artifacts.write_text("KEEP_ARTIFACTS")
        link_logs = self.d / "link_logs"
        link_logs.symlink_to(victim)

        # Wrapper must reject symlink --log-dir with or without trailing slash, in reuse and build modes.
        for extra in (["--artifacts", str(self.artifacts), "--log-dir", str(link_logs)],
                      ["--artifacts", str(self.artifacts), "--log-dir", f"{link_logs}/"],
                      ["--log-dir", str(link_logs)]):
            with self.subTest(wrapper=True, extra=extra):
                p = subprocess.run(
                    ["bash", str(LIB_DIR.parent / "test_product.sh"), "--root", str(self.d),
                     "--known", os.devnull, "--jobs", "1", *extra],
                    capture_output=True, stdin=subprocess.DEVNULL, text=True, timeout=45, env=env, check=False,
                )
                self.assertEqual(p.returncode, 2, p.stdout + p.stderr)
                self.assertEqual(victim_summary.read_text(), "KEEP_SUMMARY")
                self.assertEqual(victim_artifacts.read_text(), "KEEP_ARTIFACTS")
                self.assertFalse((victim / "p__good" / "one.log").exists())

        # Direct runner must reject symlink --log-dir and symlink --summary parent without touching victim.
        for log_arg, sum_arg in ((link_logs, link_logs / "summary.json"),
                                 (self.d / "real_logs_1", link_logs / "summary.json")):
            with self.subTest(wrapper=False, log_arg=log_arg, sum_arg=sum_arg):
                p = subprocess.run(
                    [sys.executable, "-B", str(RUNNER), "--root", str(self.d), "--artifacts", str(self.artifacts),
                     "--known", os.devnull, "--jobs", "1", "--log-dir", str(log_arg), "--summary", str(sum_arg)],
                    capture_output=True, stdin=subprocess.DEVNULL, text=True, timeout=45, env=env, check=False,
                )
                self.assertEqual(p.returncode, 2, p.stdout + p.stderr)
                self.assertEqual(victim_summary.read_text(), "KEEP_SUMMARY")
                self.assertFalse((victim / "p__good" / "one.log").exists())

        # Direct runner with a symlink --log-dir but a separate real --summary still invalidates stale green.
        self.green(False)
        p = subprocess.run(
            [sys.executable, "-B", str(RUNNER), "--root", str(self.d), "--artifacts", str(self.artifacts),
             "--known", os.devnull, "--jobs", "1", "--log-dir", str(link_logs), "--summary", str(self.summary)],
            capture_output=True, stdin=subprocess.DEVNULL, text=True, timeout=45, env=env, check=False,
        )
        self.assertEqual(p.returncode, 2, p.stdout + p.stderr)
        self.assertEqual(victim_summary.read_text(), "KEEP_SUMMARY")
        summary = json.loads(self.summary.read_bytes())
        self.assertEqual(summary["tests_passed"], 0)
        self.assertTrue(summary["unexpected"])

    def test_build_mode_failure_and_artifact_link_safety_on_reused_logs(self):
        # 1. Symlink, hardlink, and --known alias on build-mode logs/artifacts.json are rejected before build.
        for kind in ("symlink", "hardlink", "known_alias"):
            with self.subTest(kind=kind):
                case_dir = self.d / f"build_link_{kind}"
                case_logs = case_dir / "logs"
                case_sum = case_logs / "summary.json"
                env = dict(os.environ, CARGO_TARGET_DIR=str(case_dir / "target"),
                           FROB_PLANTED_TARGET_DIR=str(case_dir / "planted"))
                p_ok = subprocess.run(
                    ["bash", str(LIB_DIR.parent / "test_product.sh"), "--root", str(self.d),
                     "--artifacts", str(self.artifacts), "--known", os.devnull, "--jobs", "1",
                     "--log-dir", str(case_logs)],
                    capture_output=True, stdin=subprocess.DEVNULL, text=True, timeout=45, env=env, check=False,
                )
                self.assertEqual(p_ok.returncode, 0, p_ok.stdout + p_ok.stderr)
                build_art = case_logs / "artifacts.json"
                preserve = case_dir / "preserve"
                known_arg = os.devnull
                if kind == "symlink":
                    preserve.write_bytes(b"untouched_sym")
                    build_art.symlink_to(preserve)
                elif kind == "hardlink":
                    preserve.write_bytes(b"untouched_hard")
                    build_art.hardlink_to(preserve)
                else:
                    build_art.write_text("# user known list\n")
                    known_arg = str(build_art)
                p = subprocess.run(
                    ["bash", str(LIB_DIR.parent / "test_product.sh"), "--root", str(self.d),
                     "--known", known_arg, "--jobs", "1", "--log-dir", str(case_logs)],
                    capture_output=True, stdin=subprocess.DEVNULL, text=True, timeout=45, env=env, check=False,
                )
                self.assertEqual(p.returncode, 2, p.stdout + p.stderr)
                self.assertNotIn("building test binaries", p.stderr)
                if kind == "known_alias":
                    self.assertEqual(build_art.read_text(), "# user known list\n")
                else:
                    self.assertEqual(preserve.read_bytes(), f"untouched_{'sym' if kind == 'symlink' else 'hard'}".encode())
                summary = json.loads(case_sum.read_bytes())
                self.assertEqual(summary["tests_passed"], 0)
                self.assertTrue(summary["unexpected"])

        # 2. A failing build stand-in invalidates a prior green summary (zero real cargo builds).
        if shutil.disk_usage(self.d).free >= 42 * 1024**3:
            self.green(True)
            fake_bin = self.d / "fake_bin"
            fake_bin.mkdir()
            program(fake_bin, "cargo", 'echo "fake cargo build failed" >&2\nexit 101\n')
            env = dict(
                os.environ,
                PATH=f"{fake_bin}{os.pathsep}{os.environ.get('PATH', '')}",
                CARGO_TARGET_DIR=str(self.d / "target"),
                FROB_PLANTED_TARGET_DIR=str(self.d / "planted"),
            )
            p = subprocess.run(
                ["bash", str(LIB_DIR.parent / "test_product.sh"), "--root", str(self.d),
                 "--known", os.devnull, "--jobs", "1", "--log-dir", str(self.logs)],
                capture_output=True, stdin=subprocess.DEVNULL, text=True, timeout=45, env=env, check=False,
            )
            self.assertEqual(p.returncode, 2, p.stdout + p.stderr)
            self.assertIn("the build failed", p.stderr)
            summary = json.loads(self.summary.read_bytes())
            self.assertEqual(summary["tests_passed"], 0)
            self.assertTrue(summary["unexpected"])

    def test_build_mode_late_artifact_swap_and_normal_success(self):
        # 1. Direct _capture_stream checks via _output_fd (unconditional, no disk threshold):
        #    rejects symlink, hardlink, and protected-input inode with sentinels untouched; writes regular output.
        for kind in ("symlink", "hardlink", "normal"):
            with self.subTest(direct_capture=kind):
                cap_dir = self.d / f"cap_{kind}"
                cap_dir.mkdir()
                out_path = cap_dir / "artifacts.json"
                sentinel = cap_dir / "sentinel"
                sentinel.write_bytes(b"KEEP_DIRECT_SENTINEL")
                known_f = cap_dir / "known"
                known_f.write_text("# empty\n")
                if kind == "symlink":
                    out_path.symlink_to(sentinel)
                elif kind == "hardlink":
                    out_path.hardlink_to(sentinel)
                payload = self.artifacts.read_text()
                p = subprocess.run(
                    [
                        sys.executable, "-B", "-c",
                        ("import sys; sys.path.insert(0, sys.argv[1]); import test_product_run as tpr; "
                         "sys.exit(tpr._capture_stream(sys.argv[2], sys.argv[3:]))"),
                        str(LIB_DIR), str(out_path), str(known_f),
                    ],
                    input=payload, capture_output=True, text=True, timeout=30, check=False,
                )
                if kind == "normal":
                    self.assertEqual(p.returncode, 0, p.stdout + p.stderr)
                    self.assertEqual(out_path.read_text(), payload)
                    st = os.lstat(out_path)
                    self.assertTrue(stat.S_ISREG(st.st_mode) and st.st_nlink == 1)
                else:
                    self.assertEqual(p.returncode, 2, p.stdout + p.stderr)
                    self.assertEqual(sentinel.read_bytes(), b"KEEP_DIRECT_SENTINEL")

        # 2. Full test_product.sh build-mode end-to-end with fake cargo stand-in (zero real cargo builds):
        #    a) late symlink replacement after prepare/preflight/pre-check fails closed without touching sentinel
        #    b) late hardlink replacement after prepare/preflight/pre-check fails closed without touching sentinel
        #    c) normal build-mode success writes artifacts.json and passes tests (including relative --known)
        if shutil.disk_usage(self.d).free < 42 * 1024**3:
            self.skipTest("less than 42 GiB free in temp dir for test_product.sh disk preflight")

        ws_root = self.d / "ws_root"
        ws_root.mkdir()
        rel_known = self.d / "rel.known"
        rel_known.write_text("# relative known list\n")
        payload_file = self.d / "emit_artifacts.json"
        payload_file.write_bytes(self.artifacts.read_bytes())

        for mode in ("late_symlink", "late_hardlink", "normal_success"):
            with self.subTest(wrapper_build=mode):
                case_dir = self.d / f"wrap_{mode}"
                case_logs = case_dir / "logs"
                case_sum = case_logs / "summary.json"
                build_art = case_logs / "artifacts.json"
                fake_bin = case_dir / "bin"
                fake_bin.mkdir(parents=True)
                sentinel = case_dir / "sentinel"
                sentinel.write_bytes(f"SENTINEL_{mode}".encode())
                env = dict(
                    os.environ,
                    PATH=f"{fake_bin}{os.pathsep}{os.environ.get('PATH', '')}",
                    CARGO_TARGET_DIR=str(case_dir / "target"),
                    FROB_PLANTED_TARGET_DIR=str(case_dir / "planted"),
                )
                # Prime reused log dir with a passing reuse-mode run (leaves green summary.json, no artifacts.json).
                p_green = subprocess.run(
                    ["bash", str(LIB_DIR.parent / "test_product.sh"), "--root", str(ws_root),
                     "--artifacts", str(self.artifacts), "--known", "rel.known", "--jobs", "1",
                     "--log-dir", str(case_logs)],
                    cwd=self.d, env=env, stdin=subprocess.DEVNULL, capture_output=True, text=True, timeout=45,
                    check=False,
                )
                self.assertEqual(p_green.returncode, 0, p_green.stdout + p_green.stderr)
                self.assertFalse(build_art.exists())

                swap_cmd = ""
                if mode == "late_symlink":
                    swap_cmd = f'ln -s "{sentinel}" "{build_art}"\n'
                elif mode == "late_hardlink":
                    swap_cmd = f'ln "{sentinel}" "{build_art}"\n'
                # Swap occurs inside cargo AFTER prepare=build, frob_disk_preflight, and pre-build shell checks,
                # while _capture_stream waits on pipe stdin before opening via _output_fd.
                program(
                    fake_bin,
                    "cargo",
                    '[ "$1" = test ] || exit 64\n'
                    + swap_cmd
                    + f'cat "{payload_file}"\n',
                )
                p = subprocess.run(
                    ["bash", str(LIB_DIR.parent / "test_product.sh"), "--root", str(ws_root),
                     "--known", "rel.known", "--jobs", "1", "--log-dir", str(case_logs)],
                    cwd=self.d, env=env, stdin=subprocess.DEVNULL, capture_output=True, text=True, timeout=45,
                    check=False,
                )
                summary = json.loads(case_sum.read_bytes())
                if mode == "normal_success":
                    self.assertEqual(p.returncode, 0, p.stdout + p.stderr)
                    self.assertEqual(summary["schema"], "frob.test-product/1")
                    self.assertEqual(summary["binaries_built"], 1)
                    self.assertEqual(summary["tests_passed"], 1)
                    self.assertFalse(summary["unexpected"])
                    st = os.lstat(build_art)
                    self.assertTrue(stat.S_ISREG(st.st_mode) and st.st_nlink == 1)
                    self.assertEqual(build_art.read_bytes(), payload_file.read_bytes())
                else:
                    self.assertEqual(p.returncode, 2, p.stdout + p.stderr)
                    self.assertEqual(sentinel.read_bytes(), f"SENTINEL_{mode}".encode())
                    self.assertEqual(summary["tests_passed"], 0)
                    self.assertTrue(summary["unexpected"])

    def test_broken_pipe_during_report_leaves_summary_incomplete(self):
        self.green(False)
        r_fd, w_fd = os.pipe()
        os.close(r_fd)
        try:
            p = subprocess.run(
                [sys.executable, "-B", str(RUNNER), "--root", str(self.d), "--artifacts", str(self.artifacts),
                 "--known", os.devnull, "--jobs", "1", "--log-dir", str(self.logs), "--summary", str(self.summary)],
                stdin=subprocess.DEVNULL, stdout=w_fd, stderr=subprocess.PIPE, text=True, timeout=45, check=False,
            )
        finally:
            os.close(w_fd)
        self.assertEqual(p.returncode, 2, p.stderr)
        summary = json.loads(self.summary.read_bytes())
        self.assertEqual(summary["tests_passed"], 0)
        self.assertTrue(summary["unexpected"])


def _check(cond: bool, detail: object) -> None:
    if not cond:
        raise AssertionError(detail)


def _drive_mixed_signal() -> None:
    signal.signal(signal.SIGTERM, tpr._stop)
    signal.signal(signal.SIGINT, tpr._stop)
    signal.signal(signal.SIGHUP, tpr._stop)

    # Preempt _stop(SIGTERM) with a real SIGINT on its last executable line (catches any split
    # check-then-act handler such as `if not _STOP: _STOP.append(signum)`).
    tpr._STOP.clear()
    last_line = max(line for _, _, line in tpr._stop.__code__.co_lines() if line is not None)
    injected = False

    def trace_last(frame, event, _arg):
        nonlocal injected
        if not injected and event == "line" and frame.f_code is tpr._stop.__code__ and frame.f_lineno == last_line:
            injected = True
            sys.settrace(None)
            os.kill(os.getpid(), signal.SIGINT)
        return trace_last

    sys.settrace(trace_last)
    try:
        os.kill(os.getpid(), signal.SIGTERM)
    finally:
        sys.settrace(None)
    _check(injected, "mixed-signal trace hook did not fire")
    latched = tpr._stop_signal()
    _check(latched in (signal.SIGTERM, signal.SIGINT), tpr._STOP)
    _check(tpr._STOP == {"signal": latched}, tpr._STOP)
    os.kill(os.getpid(), signal.SIGTERM)
    os.kill(os.getpid(), signal.SIGINT)
    os.kill(os.getpid(), signal.SIGHUP)
    _check(tpr._STOP == {"signal": latched}, tpr._STOP)

    # Back-to-back SIGTERM/SIGINT/SIGHUP keeps the first signal; SIGHUP first latches SIGHUP.
    tpr._STOP.clear()
    os.kill(os.getpid(), signal.SIGTERM)
    os.kill(os.getpid(), signal.SIGINT)
    os.kill(os.getpid(), signal.SIGHUP)
    _check(tpr._STOP == {"signal": signal.SIGTERM}, tpr._STOP)
    _check(tpr._stop_signal() == signal.SIGTERM, tpr._STOP)
    tpr._STOP.clear()
    os.kill(os.getpid(), signal.SIGHUP)
    os.kill(os.getpid(), signal.SIGTERM)
    _check(tpr._STOP == {"signal": signal.SIGHUP}, tpr._STOP)
    _check(tpr._stop_signal() == signal.SIGHUP, tpr._STOP)
    print(json.dumps({"ok": True}))


def _drive_spawn_and_reap(cfg: dict[str, str]) -> None:
    d = Path(cfg["dir"])
    logs = d / "logs"
    signal.signal(signal.SIGTERM, tpr._stop)
    signal.signal(signal.SIGINT, tpr._stop)

    # A) Pre-spawn SIGTERM inside _run_process on main thread (old _LIVE_LOCK deadlock site).
    tpr._STOP.clear()
    fired = False

    def trace_pre(frame, event, _arg):
        nonlocal fired
        if not fired and event == "line" and frame.f_code is tpr._run_process.__code__:
            fired = True
            sys.settrace(None)
            os.kill(os.getpid(), signal.SIGTERM)
        return trace_pre

    b_pre = tpr.Binary("p", "0.1.0", "pre", "test", cfg["pre_bin"], str(d))
    sys.settrace(trace_pre)
    try:
        out_pre = tpr.run_test(b_pre, "a1", {}, 120.0, logs)
    finally:
        sys.settrace(None)
    _check(fired and out_pre.status == "not-run" and "stopped by signal 15" in out_pre.reason, out_pre)
    _check(not Path(cfg["marker_pre"]).exists(), "pre-spawn child launched after SIGTERM")
    _check(tpr._STOP == {"signal": signal.SIGTERM}, tpr._STOP)

    # B) Post-spawn/pre-wait gap: SIGTERM + SIGINT fire after child+descendant start, before Popen returns.
    tpr._STOP.clear()
    spawned_pids: list[int] = []
    real_popen = tpr.subprocess.Popen
    with _liveness_guard(Path(cfg["gap_guard"])), _fifo_reader(Path(cfg["gap_ready"])) as ready_fd:
        def wrapped_popen(*args, **kwargs):
            proc = real_popen(*args, **kwargs)
            spawned_pids.extend(int(tok) for tok in _read_fifo_line(ready_fd).split())
            os.kill(os.getpid(), signal.SIGTERM)
            os.kill(os.getpid(), signal.SIGINT)
            return proc

        b_gap = tpr.Binary("p", "0.1.0", "gap", "test", cfg["gap_bin"], str(d))
        tpr.subprocess.Popen = wrapped_popen
        try:
            out_g1 = tpr.run_test(b_gap, "a1", {}, 120.0, logs)
            out_g2 = tpr.run_test(b_gap, "a2", {}, 120.0, logs)
        finally:
            tpr.subprocess.Popen = real_popen
        _check(len(spawned_pids) == 2, spawned_pids)
        _check(out_g1.status == "not-run" and "stopped by signal 15" in out_g1.reason, out_g1)
        _check(out_g2.status == "not-run" and "stopped by signal 15" in out_g2.reason, out_g2)
        _check(not Path(cfg["marker_a2"]).exists(), "queued alone test launched after SIGTERM")
        _check(tpr._STOP == {"signal": signal.SIGTERM}, tpr._STOP)
        for pid in spawned_pids:
            _check(_wait_gone(pid), f"pid {pid} outlived post-spawn cancellation")

    # C) Post-reap SIGTERM right after Popen.wait returns 0 must never signal the reaped PID.
    tpr._STOP.clear()
    real_killpg, real_kill = os.killpg, os.kill
    kill_calls: list[tuple[str, int, int]] = []
    reap_fired = False

    def spy_killpg(pgid, sig):
        kill_calls.append(("killpg", pgid, sig))
        return real_killpg(pgid, sig)

    def spy_kill(pid, sig):
        kill_calls.append(("kill", pid, sig))
        return real_kill(pid, sig)

    class PostReapPopen(real_popen):
        def wait(self, timeout=None):
            nonlocal reap_fired
            rc = super().wait(timeout=timeout)
            if rc is not None and not reap_fired:
                reap_fired = True
                real_kill(os.getpid(), signal.SIGTERM)
            return rc

    tpr.os.killpg, tpr.os.kill, tpr.subprocess.Popen = spy_killpg, spy_kill, PostReapPopen
    try:
        out_r1 = tpr.run_test(tpr.Binary("p", "0.1.0", "fast_ok", "test", cfg["ok_bin"], str(d)), "first", {}, 30.0, logs)
        out_r2 = tpr.run_test(tpr.Binary("p", "0.1.0", "next_bin", "test", cfg["next_bin"], str(d)), "second", {}, 30.0, logs)
    finally:
        tpr.subprocess.Popen, tpr.os.killpg, tpr.os.kill = real_popen, real_killpg, real_kill
    _check(reap_fired and out_r1.status == "passed", out_r1)
    _check(kill_calls == [], f"signaled already-reaped pid: {kill_calls}")
    _check(tpr._STOP == {"signal": signal.SIGTERM}, tpr._STOP)
    _check(out_r2.status == "not-run" and "stopped by signal 15" in out_r2.reason, out_r2)
    _check(not Path(cfg["next_marker"]).exists(), "subsequent test launched after post-reap SIGTERM")
    print(json.dumps({"ok": True}))


def _drive_list_timeout(cfg: dict[str, str]) -> None:
    d = Path(cfg["dir"])
    pids: list[int] = []
    real_popen = tpr.subprocess.Popen
    with _liveness_guard(Path(cfg["guard"])), _fifo_reader(Path(cfg["ready"])) as ready_fd:
        def wrapped_popen(*args, **kwargs):
            proc = real_popen(*args, **kwargs)
            pids.extend(int(tok) for tok in _read_fifo_line(ready_fd).split())
            return proc

        tpr.LIST_TIMEOUT_S = 0.25
        tpr.subprocess.Popen = wrapped_popen
        t0 = time.monotonic()
        try:
            plan = tpr.plan_binary(tpr.Binary("p", "0.1.0", "list_timeout", "test", cfg["list_bin"], str(d)), {})
            elapsed = time.monotonic() - t0
        finally:
            tpr.subprocess.Popen = real_popen
        _check(plan.tests == [] and "timed out" in plan.reason, plan)
        _check(elapsed < 5.0, f"listing timeout blocked on inherited fd: {elapsed:.2f}s")
        _check(len(pids) == 2, pids)
        for pid in pids:
            _check(_wait_gone(pid), f"--list timeout descendant {pid} survived")
    print(json.dumps({"ok": True}))


def _drive_final_signal(directory: Path) -> None:
    """Deliver TERM after a passing result is written but before the runner returns."""
    exe = fake_libtest(directory, "final", {"one": "ok"})
    artifacts = directory / "test.json"
    artifacts.write_text(artifact("p", "final", "test", exe, str(directory)) + "\n" +
                         json.dumps({"reason": "build-finished", "success": True}) + "\n")
    summary = directory / "summary.json"
    sys.argv = [str(RUNNER), "--root", str(directory), "--artifacts", str(artifacts), "--jobs", "1",
                "--log-dir", str(directory / "logs"), "--summary", str(summary)]
    fired = False

    def after_write(frame, event, _arg):
        nonlocal fired
        if (
            event == "return"
            and frame.f_code is tpr._write_summary.__code__
            and not fired
            and json.loads(summary.read_bytes())["tests_passed"] == 1
        ):
            fired = True
            os.kill(os.getpid(), signal.SIGTERM)

    sys.setprofile(after_write)
    try:
        with redirect_stdout(sys.stderr):
            exit_code = tpr.main()
    finally:
        sys.setprofile(None)
    _check(fired and exit_code == 2, (fired, exit_code))
    result = json.loads(summary.read_bytes())
    _check(result["tests_passed"] == 1, result)
    _check(f"RUN STOPPED BY SIGNAL {int(signal.SIGTERM)}" in result["unexpected"], result)
    print(json.dumps({"ok": True}))


def _drive_report_signal(directory: Path) -> None:
    """Deliver TERM during stdout reporting before final summary write: summary is never transiently green."""
    exe = fake_libtest(directory, "report_sig", {"one": "ok"})
    artifacts = directory / "test.json"
    artifacts.write_text(artifact("p", "report_sig", "test", exe, str(directory)) + "\n" +
                         json.dumps({"reason": "build-finished", "success": True}) + "\n")
    summary = directory / "summary.json"
    sys.argv = [str(RUNNER), "--root", str(directory), "--artifacts", str(artifacts), "--jobs", "1",
                "--log-dir", str(directory / "logs"), "--summary", str(summary)]
    fired = False
    summary_during_print: dict[str, object] = {}

    class SignalingStream:
        def write(self, data: str) -> int:
            nonlocal fired
            if not fired and "test_product:" in data:
                fired = True
                summary_during_print.update(json.loads(summary.read_bytes()))
                os.kill(os.getpid(), signal.SIGTERM)
            return len(data)

        def flush(self) -> None:
            return None

    with redirect_stdout(SignalingStream()):
        exit_code = tpr.main()
    _check(fired and exit_code == 2, (fired, exit_code))
    _check(summary_during_print.get("tests_passed") == 0 and bool(summary_during_print.get("unexpected")),
           summary_during_print)
    result = json.loads(summary.read_bytes())
    _check(result["tests_passed"] == 1, result)
    _check(f"RUN STOPPED BY SIGNAL {int(signal.SIGTERM)}" in result["unexpected"], result)
    print(json.dumps({"ok": True}))


def _drive_case(case: str, cfg_json: str) -> int:
    try:
        cfg = json.loads(cfg_json)
    except json.JSONDecodeError as exc:
        raise ValueError(f"invalid driver config JSON: {exc}") from exc
    if case == "mixed_signal":
        _drive_mixed_signal()
    elif case == "final_signal":
        _drive_final_signal(Path(cfg["dir"]))
    elif case == "report_signal":
        _drive_report_signal(Path(cfg["dir"]))
    elif case == "spawn_and_reap":
        _drive_spawn_and_reap(cfg)
    elif case == "list_timeout":
        _drive_list_timeout(cfg)
    else:
        raise ValueError(f"unknown driver case: {case}")
    return 0


class EnvelopeChildren(unittest.TestCase):
    """Exercise the actual guard, CLI runner, workers and grandchildren through a FIFO barrier."""

    def setUp(self):
        directory = tempfile.TemporaryDirectory()
        self.addCleanup(directory.cleanup)
        self.d = Path(directory.name)
        self.ready = self.d / "ready"
        self.backstop = self.d / "backstop"
        self.result = self.d / "meter"
        self.tree = self.d / "meter.pgids"
        self.summary = self.d / "summary.json"
        self.command = [
            sys.executable, "-B", str(RUNNER), "--artifacts", str(self.d / "artifacts"),
            "--root", str(self.d), "--jobs", "2", "--timeout", "90",
            "--log-dir", str(self.d / "logs"), "--summary", str(self.summary),
        ]

    def _artifacts(self, exe: str) -> None:
        (self.d / "artifacts").write_text(
            artifact("p", "probe", "test", exe, str(self.d)) + "\n"
            + json.dumps({"reason": "build-finished", "success": True}) + "\n"
        )

    @contextmanager
    def _guard(self, *, abrupt=False, memory=False, relative_meter=False):
        env = {k: v for k, v in os.environ.items() if not k.startswith("FROB_ENVELOPE_")}
        command = self.command
        if abrupt:
            # Only the actual parent kills the runner, by its unreaped Popen handle.
            command = [
                sys.executable, "-B", "-c",
                "import sys, subprocess\n"
                "p = subprocess.Popen(sys.argv[1:], stdin=subprocess.DEVNULL)\n"
                "sys.stdin.buffer.read(1)\n"
                "p.kill()\n"
                "sys.exit(128 - p.wait())\n",
                *command,
            ]
        # A relative E2E_META_DIR belongs to the guard's cwd, not the package cwd.
        meter = self.result.relative_to(self.d.parent) if relative_meter else self.result
        guard = subprocess.Popen(
            [sys.executable, "-B", str(LIB_DIR / "envelope_guard.py"), "45",
             "0.125" if memory else "1", str(meter), str(os.getpid()), *command],
            env=env, stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.PIPE,
            cwd=self.d.parent, start_new_session=True,
        )
        try:
            yield guard
        finally:
            if guard.poll() is None:
                guard.terminate()
            try:
                guard.communicate(timeout=10)
            except subprocess.TimeoutExpired:
                _stop_owned(guard)
                raise

    def _resistant_tree(self, phase: str, stop: str) -> None:
        executable = self.d / "tree"
        executable.write_text(
            "#!/usr/bin/env python3\n"
            "import json, os, signal, sys\n"
            f"if sys.argv[1] != {phase!r}:\n"
            "    assert sys.argv[1] == '--list'\n"
            "    if '--ignored' not in sys.argv: print('hold: test')\n"
            "    sys.exit(0)\n"
            "signal.signal(signal.SIGTERM, signal.SIG_IGN)\n"
            f"fd = os.open({str(self.backstop)!r}, os.O_RDONLY)\n"
            "child = os.fork()\n"
            "if child:\n"
            "    own = [os.getpid(), child, os.getpgrp(), os.getsid(0), os.getsid(os.getppid())]\n"
            f"    with open({str(self.ready)!r}, 'w') as stream: print(json.dumps(own), file=stream)\n"
            # Touch distinct private pages in both processes. Neither alone exceeds 128 MiB.
            f"if {stop == 'memory'}: pages = b'x' * (72 * 1024 * 1024)\n"
            "os.read(fd, 1)\n"
        )
        executable.chmod(0o700)
        self._artifacts(str(executable))
        with (
            _fifo_reader(self.ready) as ready,
            _liveness_guard(self.backstop),
            self._guard(abrupt=stop == "abrupt", memory=stop == "memory") as guard,
            subprocess.Popen([sys.executable, "-I", "-c", "input()"], stdin=subprocess.PIPE,
                             start_new_session=True) as other,
        ):
            pid, child, group, sid, owner = json.loads(_read_fifo_line(ready, 25))
            self.assertEqual((group, sid), (pid, owner))
            entries = [row.split() for row in self.tree.read_text().splitlines()]
            self.assertEqual(len(entries), 1 if phase == "--list" else 3)
            self.assertEqual(entries[-1][0], str(pid))
            self.assertTrue(entries[-1][1].startswith(f"{guard.pid}:"))
            # Even a matching ancestor token must not confer ownership across sessions.
            with self.tree.open("a") as stream:
                print(other.pid, entries[-1][1], file=stream)
            if stop == "term":
                guard.terminate()
            out, err = guard.communicate(input=b"x" if stop == "abrupt" else None, timeout=25)
            self.assertEqual(guard.returncode, 143 if stop == "term" else 137, (out, err))
            values = dict(line.split("=", 1) for line in self.result.read_text().splitlines())
            self.assertEqual(values["BREACH_KIND"], "memory" if stop == "memory" else "")
            if stop == "memory":
                self.assertGreater(int(values["PEAK_RSS_BYTES"]), 128 * 1024 * 1024)
            self.assertIsNone(other.poll())
            other.communicate(input=b"finish\n", timeout=10)
            self.assertEqual(other.returncode, 0)
            for member in (pid, child):
                self.assertTrue(_wait_gone(member), f"escaped {phase} after {stop}: {member}")

    def test_list_group_dies_with_runner(self):
        self._resistant_tree("--list", "abrupt")

    def test_exact_group_dies_with_runner(self):
        self._resistant_tree("--exact", "abrupt")

    def test_outer_term_cleans_resistant_exact_group(self):
        self._resistant_tree("--exact", "term")

    def test_outer_term_cleans_resistant_listing_group(self):
        self._resistant_tree("--list", "term")

    def test_aggregate_rss_includes_listing_tree(self):
        self._resistant_tree("--list", "memory")

    def test_registration_failure_prevents_execution(self):
        marker = self.d / "started"
        self._artifacts(program(self.d, "probe", f': > "{marker}"\nexit 0\n'))
        self.tree.mkdir()
        with self._guard() as guard:
            out, err = guard.communicate(timeout=20)
            self.assertFalse(marker.exists(), (out, err))
            self.assertNotEqual(guard.returncode, 0)
            self.assertIn(b"could not start", out + err)
            self.assertEqual(json.loads(self.summary.read_text())["tests_passed"], 0)

    def test_exec_failure_and_real_list_exit_126_stay_distinct(self):
        bad = self.d / "bad"
        bad.write_text(f"#!{self.d}/absent\n")
        bad.chmod(0o700)
        self._artifacts(str(bad))
        with self._guard() as guard:
            out, err = guard.communicate(timeout=20)
            self.assertNotEqual(guard.returncode, 0)
            self.assertIn(b"could not start", out + err)
            self.assertIn(b"Errno 2", out + err)
        self._artifacts(program(self.d, "exit126", "exit 126\n"))
        with self._guard() as guard:
            out, err = guard.communicate(timeout=20)
            self.assertNotEqual(guard.returncode, 0)
            self.assertIn(b"listing its tests exited 126", out + err)
            self.assertNotIn(b"could not start", out + err)

    def test_standalone_sessions_complete_and_time_out(self):
        executable = self.d / "sessions"
        marker = self.d / "leaders"
        executable.write_text(
            "#!/usr/bin/env python3\n"
            "import os, sys, time\n"
            f"with open({str(marker)!r}, 'a') as stream:\n"
            "    print(os.getpid(), os.getpgrp(), os.getsid(0), file=stream)\n"
            "if sys.argv[1] == '--list':\n"
            "    if '--ignored' not in sys.argv: print('good: test\\nhold: test')\n"
            "elif sys.argv[2] == 'hold': time.sleep(15)\n"
            f"else: print({ok_output('good')!r})\n"
        )
        executable.chmod(0o700)
        self._artifacts(str(executable))
        self.command[self.command.index("--timeout") + 1] = "3"
        result = subprocess.run(self.command, capture_output=True, timeout=30,
                                env={k: v for k, v in os.environ.items() if not k.startswith("FROB_ENVELOPE_")})
        self.assertEqual(result.returncode, 1, (result.stdout, result.stderr))
        self.assertIn(b"NOT RUN p/probe hold: timed out", result.stdout)
        self.assertEqual(json.loads(self.summary.read_text())["tests_passed"], 1)
        rows = marker.read_text().splitlines()
        self.assertEqual(len(rows), 4)
        for row in rows:
            pid, group, session = map(int, row.split())
            self.assertEqual((group, session), (pid, pid))
            self.assertTrue(_wait_gone(pid))

    def test_two_lists_and_parallel_jobs_register_before_exec(self):
        self._artifacts(fake_libtest(self.d, "probe", {"first": "ok", "second": "ok"}))
        with self._guard(relative_meter=True) as guard:
            out, err = guard.communicate(timeout=25)
            self.assertEqual(guard.returncode, 0, (out, err))
            self.assertEqual(json.loads(self.summary.read_text())["tests_passed"], 2)
            rows = [row.split() for row in self.tree.read_text().splitlines()]
            self.assertEqual(len(rows), 4)
            self.assertTrue(all(token.startswith(f"{guard.pid}:") for _, token in rows))


class SignalCancellation(unittest.TestCase):
    """Watchdog-bounded subprocess regressions for signal safety, gaps, post-reap and --list."""

    def setUp(self):
        self.dir = tempfile.TemporaryDirectory()
        self.d = Path(self.dir.name)

    def tearDown(self):
        self.dir.cleanup()

    def _run_driver(self, case: str, cfg: dict[str, str], timeout: float = 15.0) -> None:
        proc = subprocess.Popen(
            [sys.executable, "-B", str(Path(__file__).resolve()), "--drive", case, json.dumps(cfg)],
            stdin=subprocess.DEVNULL,
            stdout=subprocess.PIPE,
            stderr=subprocess.PIPE,
            text=True,
            start_new_session=True,
        )
        try:
            out, err = proc.communicate(timeout=timeout)
        except subprocess.TimeoutExpired:
            _stop_owned(proc)
            self.fail(f"driver {case} hung past {timeout:.1f}s watchdog")
        finally:
            _stop_owned(proc)
        self.assertEqual(proc.returncode, 0, out + err)
        try:
            data = json.loads(out.strip())
        except json.JSONDecodeError as exc:
            self.fail(f"driver {case} emitted invalid JSON: {exc}\nstdout:\n{out}\nstderr:\n{err}")
        self.assertTrue(data.get("ok"), data)

    def test_mixed_signal_reentry_latches_single_stable_signal(self):
        self._run_driver("mixed_signal", {})

    def test_signal_after_final_summary_prevents_green_result(self):
        self._run_driver("final_signal", {"dir": str(self.d)}, timeout=30.0)

    def test_signal_during_stdout_report_never_exposes_transient_green(self):
        self._run_driver("report_signal", {"dir": str(self.d)}, timeout=30.0)

    def test_signal_around_spawn_and_after_reap(self):
        marker_pre = self.d / "pre_started"
        marker_a2 = self.d / "a2_started"
        next_marker = self.d / "next_started"
        gap_guard = self.d / "gap.guard"
        gap_ready = self.d / "gap.ready"
        self._run_driver(
            "spawn_and_reap",
            {
                "dir": str(self.d),
                "marker_pre": str(marker_pre),
                "marker_a2": str(marker_a2),
                "next_marker": str(next_marker),
                "gap_guard": str(gap_guard),
                "gap_ready": str(gap_ready),
                "pre_bin": program(self.d, "pre_sleeper", f': > "{marker_pre}"\nsleep 10\n'),
                "gap_bin": program(
                    self.d,
                    "gap_sleeper",
                    f'[ "$1" = --exact ] || exit 64\nif [ "$2" = a2 ]; then : > "{marker_a2}"; exit 0; fi\n'
                    + _tree_wait_snippet(gap_guard, gap_ready),
                ),
                "ok_bin": fake_libtest(self.d, "fast_ok", {"first": "ok"}),
                "next_bin": program(self.d, "next_bin", f': > "{next_marker}"\nexit 0\n'),
            },
        )

    def _assert_signal_stops_runner(self, mode: str, sig: signal.Signals) -> None:
        sig_name = sig.name
        case_dir = self.d / f"{mode}_{sig_name.lower()}"
        case_dir.mkdir()
        guard = case_dir / "guard.fifo"
        ready = case_dir / "ready.fifo"
        blocked_markers: list[Path] = []
        known_path: Path | None = None
        if mode == "enumeration":
            b1_after, b2_launched = case_dir / "b1_after", case_dir / "b2_launched"
            blocked_markers = [b1_after, b2_launched]
            bin1 = program(
                case_dir,
                "list_hang",
                f'if [ "$1" = --list ]; then\n'
                f'  if [ "$4" = --ignored ]; then : > "{b1_after}"; exit 0; fi\n'
                + _tree_wait_snippet(guard, ready)
                + f'  exit 0\nfi\n: > "{b1_after}"\nexit 0\n',
            )
            bin2 = program(case_dir, "queued_bin", f': > "{b2_launched}"\nexit 0\n')
            artifacts_lines = [
                artifact("p", "a_list_hang", "test", bin1, str(case_dir)),
                artifact("p", "b_queued_bin", "test", bin2, str(case_dir)),
            ]
            jobs = "1"
            want_counts = lambda s: (s["binaries_run"], s["not_run"], s["tests_passed"], s["tests_failed"]) == (2, 2, 0, 0)
        else:
            a2_launched = case_dir / "a2_launched"
            blocked_markers = [a2_launched]
            par = fake_libtest(case_dir, "par", {"p1": "ok"})
            solo = program(
                case_dir,
                "solo",
                'if [ "$1" = --list ]; then\n'
                '  [ "$4" = --ignored ] && exit 0\n'
                '  printf \'a1: test\\na2: test\\n\'; exit 0\nfi\n'
                f'[ "$1" = --exact ] || exit 64\nif [ "$2" = a2 ]; then : > "{a2_launched}"; exit 0; fi\n'
                + _tree_wait_snippet(guard, ready),
            )
            artifacts_lines = [
                artifact("p", "par", "test", par, str(case_dir)),
                artifact("p", "solo", "test", solo, str(case_dir)),
            ]
            known_path = case_dir / "known"
            known_path.write_text("alone p/solo a1 timing budget\nalone p/solo a2 timing budget\n")
            jobs = "2"
            want_counts = lambda s: (s["tests_passed"], s["tests_failed"], s["tests_not_run"]) == (1, 0, 2)

        artifacts = case_dir / "artifacts.json"
        artifacts.write_text("\n".join([*artifacts_lines, json.dumps({"reason": "build-finished", "success": True})]) + "\n")
        summary_path = case_dir / "summary.json"
        cmd = [
            sys.executable, "-B", str(RUNNER), "--artifacts", str(artifacts), "--root", str(case_dir),
            "--jobs", jobs, "--timeout", "120", "--log-dir", str(case_dir / "logs"),
            "--summary", str(summary_path),
        ]
        if known_path is not None:
            cmd.extend(["--known", str(known_path)])
        with _liveness_guard(guard), _fifo_reader(ready) as ready_fd:
            runner = subprocess.Popen(
                cmd, stdin=subprocess.DEVNULL, stdout=subprocess.PIPE, stderr=subprocess.PIPE,
                text=True, start_new_session=True,
            )
            try:
                pids = [int(tok) for tok in _read_fifo_line(ready_fd).split()]
                self.assertEqual(len(pids), 2, pids)
                for pid in pids:
                    os.kill(pid, 0)
                runner.send_signal(sig)
                try:
                    out, err = runner.communicate(timeout=15.0)
                except subprocess.TimeoutExpired:
                    self.fail(f"runner hung past 15s watchdog after {sig_name} during {mode}")
                self.assertEqual(runner.returncode, 2, out + err)
                self.assertIn(f"stopped by signal {int(sig)}", err)
                # Verify both parent and descendant are dead BEFORE closing the liveness guard.
                for pid in pids:
                    self.assertTrue(_wait_gone(pid), f"{mode} process {pid} survived runner {sig_name}")
            finally:
                _stop_owned(runner)

        for marker in blocked_markers:
            self.assertFalse(marker.exists(), f"{marker.name} launched after {sig_name} during {mode}")
        try:
            summary = json.loads(summary_path.read_text())
        except (OSError, json.JSONDecodeError) as exc:
            self.fail(f"{mode} {sig_name} summary missing or invalid JSON: {exc}")
        self.assertTrue(want_counts(summary), summary)

    def test_sigterm_kills_process_group_and_stops_queue(self):
        # Parameterized E2E checks: SIGTERM during --list enumeration and during main-thread alone_units.
        for mode in ("enumeration", "alone"):
            with self.subTest(mode=mode):
                self._assert_signal_stops_runner(mode, signal.SIGTERM)

    def test_sighup_kills_process_group_and_stops_queue(self):
        # Parameterized E2E checks: SIGHUP during --list enumeration and during main-thread alone_units.
        for mode in ("enumeration", "alone"):
            with self.subTest(mode=mode):
                self._assert_signal_stops_runner(mode, signal.SIGHUP)

    def test_listing_timeout_kills_descendant_without_pipe_hang(self):
        guard = self.d / "list_timeout.guard"
        ready = self.d / "list_timeout.ready"
        list_bin = program(
            self.d,
            "list_timeout",
            "printf 'partial_output: test\\n'\n" + _tree_wait_snippet(guard, ready),
        )
        self._run_driver(
            "list_timeout",
            {"dir": str(self.d), "guard": str(guard), "ready": str(ready), "list_bin": list_bin},
        )


if __name__ == "__main__":
    os.environ.pop("RUST_TEST_THREADS", None)
    if len(sys.argv) == 4 and sys.argv[1] == "--drive":
        sys.exit(_drive_case(sys.argv[2], sys.argv[3]))
    unittest.main(verbosity=2)
