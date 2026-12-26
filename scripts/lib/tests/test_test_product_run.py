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
import signal
import stat
import subprocess
import sys
import tempfile
import time
import unittest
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


def _cleanup_pids(*pids: int) -> None:
    for pid in pids:
        if pid <= 0:
            continue
        try:
            os.killpg(pid, signal.SIGKILL)
        except OSError:
            pass
        try:
            os.kill(pid, signal.SIGKILL)
        except OSError:
            pass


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

    def test_list_keeps_tests_not_benchmarks(self):
        self.assertEqual(tpr.parse_list("a: test\nm::b: test\nbig: bench\n\n"), ["a", "m::b"])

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


class SignalCancellation(unittest.TestCase):
    """Watchdog-bounded subprocess regressions for signal safety, gaps, post-reap and --list."""

    def setUp(self):
        self.dir = tempfile.TemporaryDirectory()
        self.d = Path(self.dir.name)

    def tearDown(self):
        self.dir.cleanup()

    def _run_driver(self, name: str, source: str, timeout: float = 15.0) -> subprocess.CompletedProcess:
        driver = self.d / name
        driver.write_text(source)
        proc = subprocess.Popen(
            [sys.executable, "-B", str(driver)],
            stdin=subprocess.DEVNULL,
            stdout=subprocess.PIPE,
            stderr=subprocess.PIPE,
            text=True,
            start_new_session=True,
        )
        try:
            out, err = proc.communicate(timeout=timeout)
        except subprocess.TimeoutExpired:
            _cleanup_pids(proc.pid)
            try:
                out, err = proc.communicate(timeout=5)
            except subprocess.TimeoutExpired:
                out, err = "", ""
            self.fail(f"{name} hung past {timeout:.1f}s watchdog\nstdout:\n{out}\nstderr:\n{err}")
        return subprocess.CompletedProcess(proc.args, proc.returncode, out, err)

    def test_sigterm_during_alone_spawn_and_post_spawn_gap_does_not_deadlock_or_strand(self):
        # Subcase A reproduces SIGTERM interrupting main inside run_test/_run_process pre-spawn
        # (previously deadlocked _LIVE_LOCK at :413 -> _stop :66).
        # Subcase B reproduces the post-spawn/pre-wait gap (SIGTERM + back-to-back SIGINT firing
        # right after Popen spawns a child + live grandchild, before Popen returns to _run_process).
        marker_pre = self.d / "pre_started"
        marker_a2 = self.d / "a2_started"
        fifo = self.d / "post_spawn.fifo"
        os.mkfifo(fifo)
        pre_bin = program(
            self.d,
            "pre_sleeper",
            f': > "{marker_pre}"\nsleep 60\n',
        )
        gap_bin = program(
            self.d,
            "gap_sleeper",
            f'''[ "$1" = --exact ] || exit 64
if [ "$2" = a2 ]; then
  : > "{marker_a2}"
  exit 0
fi
sleep 60 &
gpid=$!
printf '%s %s\\n' "$$" "$gpid" > "{fifo}"
wait "$gpid"
''',
        )
        driver_src = f"""
import json, os, select, signal, sys, time
from pathlib import Path

sys.path.insert(0, {str(LIB_DIR)!r})
import test_product_run as tpr

d = Path({str(self.d)!r})
logs = d / "logs"

def read_fifo_line(fd, timeout=10.0):
    deadline = time.monotonic() + timeout
    buf = bytearray()
    while True:
        rem = deadline - time.monotonic()
        if rem <= 0:
            raise TimeoutError("fifo timeout")
        ready, _, _ = select.select([fd], [], [], rem)
        if not ready:
            continue
        try:
            chunk = os.read(fd, 4096)
        except BlockingIOError:
            continue
        if not chunk:
            continue
        buf.extend(chunk)
        if b"\\n" in buf:
            return buf.split(b"\\n", 1)[0].decode("utf-8")

def wait_gone(pid, timeout=5.0):
    deadline = time.monotonic() + timeout
    while True:
        try:
            os.kill(pid, 0)
        except ProcessLookupError:
            return True
        if time.monotonic() >= deadline:
            return False
        time.sleep(0.01)

signal.signal(signal.SIGTERM, tpr._stop)
signal.signal(signal.SIGINT, tpr._stop)

# Subcase A: real SIGTERM injected via sys.settrace inside _run_process pre-spawn on main thread.
tpr._STOP.clear()
fired = False
def trace_pre(frame, event, _arg):
    global fired
    if not fired and event == "line" and frame.f_code is tpr._run_process.__code__:
        fired = True
        sys.settrace(None)
        os.kill(os.getpid(), signal.SIGTERM)
    return trace_pre

b_pre = tpr.Binary("p", "0.1.0", "pre", "test", {pre_bin!r}, str(d))
sys.settrace(trace_pre)
try:
    out_pre = tpr.run_test(b_pre, "a1", {{}}, 120.0, logs)
finally:
    sys.settrace(None)
assert fired, "trace hook did not fire"
assert out_pre.status == "not-run", out_pre
assert "stopped by signal 15" in out_pre.reason, out_pre
assert not Path({str(marker_pre)!r}).exists(), "pre-spawn child launched after SIGTERM"
assert tpr._STOP == [signal.SIGTERM], tpr._STOP

# Subcase B: real SIGTERM + back-to-back SIGINT injected AFTER Popen spawns child+grandchild,
# BEFORE Popen returns to _run_process (closes the post-spawn/pre-register gap).
tpr._STOP.clear()
fifo_fd = os.open({str(fifo)!r}, os.O_RDWR | os.O_NONBLOCK)
spawned_pids = []
real_popen = tpr.subprocess.Popen
def wrapped_popen(*args, **kwargs):
    proc = real_popen(*args, **kwargs)
    line = read_fifo_line(fifo_fd, timeout=10.0)
    spawned_pids.extend(int(tok) for tok in line.split())
    os.kill(os.getpid(), signal.SIGTERM)
    os.kill(os.getpid(), signal.SIGINT)
    return proc

b_gap = tpr.Binary("p", "0.1.0", "gap", "test", {gap_bin!r}, str(d))
tpr.subprocess.Popen = wrapped_popen
try:
    out_gap1 = tpr.run_test(b_gap, "a1", {{}}, 120.0, logs)
    out_gap2 = tpr.run_test(b_gap, "a2", {{}}, 120.0, logs)
    assert len(spawned_pids) == 2, spawned_pids
    assert out_gap1.status == "not-run", out_gap1
    assert "stopped by signal 15" in out_gap1.reason, out_gap1
    assert out_gap2.status == "not-run", out_gap2
    assert "stopped by signal 15" in out_gap2.reason, out_gap2
    assert not Path({str(marker_a2)!r}).exists(), "queued alone test launched after SIGTERM"
    assert tpr._STOP == [signal.SIGTERM], tpr._STOP
    for pid in spawned_pids:
        assert wait_gone(pid), f"pid {{pid}} outlived post-spawn cancellation"
finally:
    tpr.subprocess.Popen = real_popen
    os.close(fifo_fd)
    for pid in spawned_pids:
        for fn in (os.killpg, os.kill):
            try:
                fn(pid, signal.SIGKILL)
            except OSError:
                pass
print(json.dumps({{"ok": True, "pids": spawned_pids}}))
"""
        r = self._run_driver("driver_spawn_gap.py", driver_src, timeout=15.0)
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        data = json.loads(r.stdout.strip())
        self.assertTrue(data["ok"])
        for pid in data["pids"]:
            self.assertTrue(_wait_gone(pid, timeout=5.0), f"pid {pid} still alive")

    def test_post_reap_signal_never_kills_reaped_pid(self):
        # Inject real SIGTERM immediately after Popen.wait() returns 0 (reaping the child).
        # No killpg/kill may target the already-reaped PID, and no subsequent test may launch.
        next_marker = self.d / "next_started"
        ok_bin = fake_libtest(self.d, "fast_ok", {"first": "ok"})
        next_bin = program(self.d, "next_bin", f': > "{next_marker}"\nexit 0\n')
        driver_src = f"""
import json, os, signal, sys
from pathlib import Path

sys.path.insert(0, {str(LIB_DIR)!r})
import test_product_run as tpr

d = Path({str(self.d)!r})
logs = d / "logs"

real_killpg = os.killpg
real_kill = os.kill
real_popen = tpr.subprocess.Popen
kill_calls = []
signal_injected = False

def spy_killpg(pgid, sig):
    kill_calls.append(("killpg", pgid, sig))
    return real_killpg(pgid, sig)

def spy_kill(pid, sig):
    kill_calls.append(("kill", pid, sig))
    return real_kill(pid, sig)

class PostReapPopen(real_popen):
    def wait(self, timeout=None):
        global signal_injected
        rc = super().wait(timeout=timeout)
        if rc is not None and not signal_injected:
            signal_injected = True
            real_kill(os.getpid(), signal.SIGTERM)
        return rc

signal.signal(signal.SIGTERM, tpr._stop)
tpr._STOP.clear()
tpr.os.killpg = spy_killpg
tpr.os.kill = spy_kill
tpr.subprocess.Popen = PostReapPopen
try:
    b1 = tpr.Binary("p", "0.1.0", "fast_ok", "test", {ok_bin!r}, str(d))
    b2 = tpr.Binary("p", "0.1.0", "next_bin", "test", {next_bin!r}, str(d))
    out1 = tpr.run_test(b1, "first", {{}}, 30.0, logs)
    out2 = tpr.run_test(b2, "second", {{}}, 30.0, logs)
finally:
    tpr.subprocess.Popen = real_popen
    tpr.os.killpg = real_killpg
    tpr.os.kill = real_kill

assert signal_injected, "post-reap signal hook did not fire"
assert out1.status == "passed", out1
assert kill_calls == [], f"signaled already-reaped pid: {{kill_calls}}"
assert tpr._STOP == [signal.SIGTERM], tpr._STOP
assert out2.status == "not-run", out2
assert "stopped by signal 15" in out2.reason, out2
assert not Path({str(next_marker)!r}).exists(), "subsequent test launched after post-reap SIGTERM"
print(json.dumps({{"ok": True}}))
"""
        r = self._run_driver("driver_post_reap.py", driver_src, timeout=15.0)
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        self.assertTrue(json.loads(r.stdout.strip())["ok"])

    def test_sigterm_during_enumeration_kills_list_tree_and_stops_further_launches(self):
        # Interrupt the real runner during --list with a live descendant inheriting stdout/stderr,
        # and a second binary queued behind it (--jobs 1).
        fifo = self.d / "list_ready.fifo"
        os.mkfifo(fifo)
        b1_after = self.d / "b1_after_list"
        b2_launched = self.d / "b2_launched"
        bin1 = program(
            self.d,
            "list_hang",
            f'''if [ "$1" = --list ]; then
  if [ "$4" = --ignored ]; then
    : > "{b1_after}"
    exit 0
  fi
  sleep 60 &
  gpid=$!
  printf '%s %s\\n' "$$" "$gpid" > "{fifo}"
  wait "$gpid"
  exit 0
fi
: > "{b1_after}"
exit 0
''',
        )
        bin2 = program(
            self.d,
            "queued_bin",
            f': > "{b2_launched}"\nexit 0\n',
        )
        artifacts = self.d / "artifacts.json"
        artifacts.write_text(
            "\n".join([
                artifact("p", "a_list_hang", "test", bin1, str(self.d)),
                artifact("p", "b_queued_bin", "test", bin2, str(self.d)),
                json.dumps({"reason": "build-finished", "success": True}),
            ])
            + "\n"
        )
        summary_path = self.d / "summary.json"
        fifo_fd = os.open(fifo, os.O_RDWR | os.O_NONBLOCK)
        pids: list[int] = []
        runner = subprocess.Popen(
            [
                sys.executable,
                "-B",
                str(RUNNER),
                "--artifacts",
                str(artifacts),
                "--root",
                str(self.d),
                "--jobs",
                "1",
                "--timeout",
                "120",
                "--log-dir",
                str(self.d / "logs"),
                "--summary",
                str(summary_path),
            ],
            stdin=subprocess.DEVNULL,
            stdout=subprocess.PIPE,
            stderr=subprocess.PIPE,
            text=True,
            start_new_session=True,
        )
        try:
            line = _read_fifo_line(fifo_fd, timeout=10.0)
            pids = [int(tok) for tok in line.split()]
            self.assertEqual(len(pids), 2, line)
            for pid in pids:
                os.kill(pid, 0)  # both --list parent and descendant are live
            runner.terminate()
            try:
                out, err = runner.communicate(timeout=15.0)
            except subprocess.TimeoutExpired:
                self.fail("runner hung past 15s watchdog after SIGTERM during --list")

            self.assertEqual(runner.returncode, 2, out + err)
            self.assertIn("stopped by signal 15", err)
            for pid in pids:
                self.assertTrue(_wait_gone(pid, timeout=5.0), f"--list process {pid} survived runner SIGTERM")
            self.assertFalse(b1_after.exists(), "--ignored or test launched for bin1 after SIGTERM")
            self.assertFalse(b2_launched.exists(), "queued bin2 launched after SIGTERM")
            s = json.loads(summary_path.read_text())
            self.assertEqual((s["binaries_run"], s["not_run"], s["tests_passed"], s["tests_failed"]), (2, 2, 0, 0))
        finally:
            os.close(fifo_fd)
            if runner.poll() is None:
                _cleanup_pids(runner.pid)
                try:
                    runner.wait(timeout=5.0)
                except subprocess.TimeoutExpired:
                    pass
            _cleanup_pids(*pids)

    def test_sigterm_during_alone_end_to_end_kills_group_and_starts_no_further_alone(self):
        # Interrupt the real runner on main thread during alone_units with a live grandchild
        # and a second alone test queued behind it.
        fifo = self.d / "alone_ready.fifo"
        os.mkfifo(fifo)
        a2_launched = self.d / "a2_launched"
        par = fake_libtest(self.d, "par", {"p1": "ok"})
        solo = program(
            self.d,
            "solo",
            f'''if [ "$1" = --list ]; then
  [ "$4" = --ignored ] && exit 0
  printf 'a1: test\\na2: test\\n'
  exit 0
fi
[ "$1" = --exact ] || exit 64
if [ "$2" = a2 ]; then
  : > "{a2_launched}"
  exit 0
fi
sleep 60 &
gpid=$!
printf '%s %s\\n' "$$" "$gpid" > "{fifo}"
wait "$gpid"
''',
        )
        artifacts = self.d / "artifacts.json"
        artifacts.write_text(
            "\n".join([
                artifact("p", "par", "test", par, str(self.d)),
                artifact("p", "solo", "test", solo, str(self.d)),
                json.dumps({"reason": "build-finished", "success": True}),
            ])
            + "\n"
        )
        known = self.d / "known"
        known.write_text("alone p/solo a1 timing budget\nalone p/solo a2 timing budget\n")
        summary_path = self.d / "summary.json"
        fifo_fd = os.open(fifo, os.O_RDWR | os.O_NONBLOCK)
        pids: list[int] = []
        runner = subprocess.Popen(
            [
                sys.executable,
                "-B",
                str(RUNNER),
                "--artifacts",
                str(artifacts),
                "--root",
                str(self.d),
                "--known",
                str(known),
                "--jobs",
                "2",
                "--timeout",
                "120",
                "--log-dir",
                str(self.d / "logs"),
                "--summary",
                str(summary_path),
            ],
            stdin=subprocess.DEVNULL,
            stdout=subprocess.PIPE,
            stderr=subprocess.PIPE,
            text=True,
            start_new_session=True,
        )
        try:
            line = _read_fifo_line(fifo_fd, timeout=10.0)
            pids = [int(tok) for tok in line.split()]
            self.assertEqual(len(pids), 2, line)
            for pid in pids:
                os.kill(pid, 0)
            runner.terminate()
            try:
                out, err = runner.communicate(timeout=15.0)
            except subprocess.TimeoutExpired:
                self.fail("runner hung past 15s watchdog after SIGTERM during alone test")

            self.assertEqual(runner.returncode, 2, out + err)
            self.assertIn("stopped by signal 15", err)
            for pid in pids:
                self.assertTrue(_wait_gone(pid, timeout=5.0), f"alone process {pid} survived runner SIGTERM")
            self.assertFalse(a2_launched.exists(), "queued alone test a2 launched after SIGTERM")
            s = json.loads(summary_path.read_text())
            self.assertEqual((s["tests_passed"], s["tests_failed"], s["tests_not_run"]), (1, 0, 2))
        finally:
            os.close(fifo_fd)
            if runner.poll() is None:
                _cleanup_pids(runner.pid)
                try:
                    runner.wait(timeout=5.0)
                except subprocess.TimeoutExpired:
                    pass
            _cleanup_pids(*pids)

    def test_listing_timeout_kills_descendant_without_pipe_hang(self):
        # A --list child whose descendant inherits stdout/stderr must time out promptly, kill the
        # entire process group, and never block waiting for pipe EOF.
        fifo = self.d / "list_timeout.fifo"
        os.mkfifo(fifo)
        list_bin = program(
            self.d,
            "list_timeout",
            f'''sleep 60 &
gpid=$!
printf 'partial_output: test\\n'
printf '%s %s\\n' "$$" "$gpid" > "{fifo}"
wait "$gpid"
''',
        )
        driver_src = f"""
import json, os, select, signal, sys, time
from pathlib import Path

sys.path.insert(0, {str(LIB_DIR)!r})
import test_product_run as tpr

d = Path({str(self.d)!r})
fifo_fd = os.open({str(fifo)!r}, os.O_RDWR | os.O_NONBLOCK)
pids = []
real_popen = tpr.subprocess.Popen

def read_fifo_line(fd, timeout=10.0):
    deadline = time.monotonic() + timeout
    buf = bytearray()
    while True:
        rem = deadline - time.monotonic()
        if rem <= 0:
            raise TimeoutError("fifo timeout")
        ready, _, _ = select.select([fd], [], [], rem)
        if not ready:
            continue
        try:
            chunk = os.read(fd, 4096)
        except BlockingIOError:
            continue
        if not chunk:
            continue
        buf.extend(chunk)
        if b"\\n" in buf:
            return buf.split(b"\\n", 1)[0].decode("utf-8")

def wait_gone(pid, timeout=5.0):
    deadline = time.monotonic() + timeout
    while True:
        try:
            os.kill(pid, 0)
        except ProcessLookupError:
            return True
        if time.monotonic() >= deadline:
            return False
        time.sleep(0.01)

def wrapped_popen(*args, **kwargs):
    proc = real_popen(*args, **kwargs)
    line = read_fifo_line(fifo_fd, timeout=10.0)
    pids.extend(int(tok) for tok in line.split())
    return proc

tpr.LIST_TIMEOUT_S = 0.25
tpr.subprocess.Popen = wrapped_popen
t0 = time.monotonic()
try:
    b = tpr.Binary("p", "0.1.0", "list_timeout", "test", {list_bin!r}, str(d))
    plan = tpr.plan_binary(b, {{}})
    elapsed = time.monotonic() - t0
    assert plan.tests == [], plan
    assert "timed out" in plan.reason, plan
    assert elapsed < 5.0, f"listing timeout blocked on inherited fd: {{elapsed:.2f}}s"
    assert len(pids) == 2, pids
    for pid in pids:
        assert wait_gone(pid), f"--list timeout descendant {{pid}} survived"
finally:
    tpr.subprocess.Popen = real_popen
    os.close(fifo_fd)
    for pid in pids:
        for fn in (os.killpg, os.kill):
            try:
                fn(pid, signal.SIGKILL)
            except OSError:
                pass

print(json.dumps({{"ok": True, "pids": pids, "elapsed": round(elapsed, 3)}}))
"""
        r = self._run_driver("driver_list_timeout.py", driver_src, timeout=15.0)
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        data = json.loads(r.stdout.strip())
        self.assertTrue(data["ok"])
        for pid in data["pids"]:
            self.assertTrue(_wait_gone(pid, timeout=5.0), f"--list timeout descendant {pid} survived")


if __name__ == "__main__":
    os.environ.pop("RUST_TEST_THREADS", None)
    unittest.main(verbosity=2)
