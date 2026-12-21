#!/usr/bin/env python3
"""Unit tests and negative controls for test_product_run.py (RC2-07).

The runner is driven with small executables that behave like libtest binaries: one passes, one
fails with a panic, one is killed by a signal, one hangs past the timeout, one exits without a
result line. Each must land in its class; no killed or unfinished binary may count as passed.
Run: python3 scripts/lib/tests/test_test_product_run.py
"""
from __future__ import annotations

import json
import os
import stat
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

LIB_DIR = Path(__file__).resolve().parents[1]
RUNNER = LIB_DIR / "test_product_run.py"
if str(LIB_DIR) not in sys.path:
    sys.path.insert(0, str(LIB_DIR))

import test_product_run as tpr  # noqa: E402

PASSING = """running 2 tests
test a ... ok
test b ... ok

test result: ok. 2 passed; 0 failed; 1 ignored; 0 measured; 0 filtered out; finished in 0.00s
"""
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


def write_exe(directory: Path, name: str, body: str) -> str:
    path = directory / name
    path.write_text("#!/bin/sh\n" + body)
    path.chmod(path.stat().st_mode | stat.S_IXUSR)
    return str(path)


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

    def test_output_passing(self):
        self.assertEqual(tpr.parse_output(PASSING), (2, 0, 1, True, {}))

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

    def test_known_file(self):
        with tempfile.TemporaryDirectory() as d:
            p = Path(d) / "known"
            p.write_text("# c\nknown a/t one frob-x-1 because\nskip a/slow starts cargo\n")
            self.assertEqual(tpr.read_known(p), ({"a/t": {"one": "frob-x-1: because"}}, {"a/slow": "starts cargo"}))
            p.write_text("known a/t one\n")
            with self.assertRaises(ValueError):
                tpr.read_known(p)


class Classification(unittest.TestCase):
    def setUp(self):
        self.dir = tempfile.TemporaryDirectory()
        self.d = Path(self.dir.name)
        self.logs = self.d / "logs"
        self.logs.mkdir()

    def tearDown(self):
        self.dir.cleanup()

    def run_body(self, body: str, timeout: float = 30.0) -> tpr.Outcome:
        exe = write_exe(self.d, "t", body)
        b = tpr.Binary("p", "0.1.0", "t", "test", exe, str(self.d))
        return tpr.run_one(b, {"FROB_X": "1"}, timeout, self.logs)

    def test_passing_binary_gets_cargo_environment(self):
        out = self.run_body(
            f"cat <<'EOF'\n{PASSING}EOF\n"
            '[ "$(cd "$CARGO_MANIFEST_DIR" && pwd -P)" = "$(pwd -P)" ] && [ "$CARGO_PKG_NAME" = p ] && [ "$FROB_X" = 1 ] '
            '&& [ "$RUST_TEST_THREADS" = 1 ] || exit 3\n')
        self.assertEqual((out.status, out.passed, out.ignored), ("passed", 2, 1))

    def test_failing_binary_names_the_test(self):
        out = self.run_body(f"cat <<'EOF'\n{FAILING}EOF\nexit 101\n")
        self.assertEqual(out.status, "failed")
        self.assertIn("bad_margin", out.failures)

    def test_killed_binary_is_not_run_never_passed(self):
        # Negative control: the binary prints a passing result, then is killed.
        out = self.run_body(f"cat <<'EOF'\n{PASSING}EOF\nkill -9 $$\n")
        self.assertEqual(out.status, "not-run")
        self.assertIn("signal 9", out.reason)

    def test_hung_binary_times_out_as_not_run(self):
        out = self.run_body("sleep 30\n", timeout=1.0)
        self.assertEqual(out.status, "not-run")
        self.assertIn("timed out", out.reason)

    def test_exit_without_result_line_is_not_run(self):
        out = self.run_body("echo starting\nexit 0\n")
        self.assertEqual(out.status, "not-run")

    def test_nonzero_exit_after_ok_result_is_failed(self):
        out = self.run_body(f"cat <<'EOF'\n{PASSING}EOF\nexit 1\n")
        self.assertEqual(out.status, "failed")


class EndToEnd(unittest.TestCase):
    """The runner's exit status over a whole artifact list, with a known list."""

    def setUp(self):
        self.dir = tempfile.TemporaryDirectory()
        self.d = Path(self.dir.name)
        good = write_exe(self.d, "good", f"cat <<'EOF'\n{PASSING}EOF\n")
        bad = write_exe(self.d, "bad", f"cat <<'EOF'\n{FAILING}EOF\nexit 101\n")
        slow = write_exe(self.d, "slow", "sleep 30\n")
        self.artifacts = self.d / "a.json"
        self.artifacts.write_text("\n".join([
            artifact("p", "good", "test", good, str(self.d)),
            artifact("p", "bad", "test", bad, str(self.d)),
            artifact("p", "slow", "test", slow, str(self.d)),
        ]) + "\n")

    def tearDown(self):
        self.dir.cleanup()

    def run_runner(self, known: str) -> subprocess.CompletedProcess:
        kp = self.d / "known"
        kp.write_text(known)
        return subprocess.run([sys.executable, str(RUNNER), "--artifacts", str(self.artifacts), "--root",
                               str(self.d), "--known", str(kp), "--jobs", "2", "--timeout", "20",
                               "--log-dir", str(self.d / "logs"), "--summary", str(self.d / "s.json")],
                              capture_output=True, text=True, timeout=120)

    def test_known_failure_and_skip_exit_zero(self):
        r = self.run_runner("known p/bad bad_margin frob-x-1 tracked\nskip p/slow sleeps\n")
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        s = json.loads((self.d / "s.json").read_text())
        self.assertEqual((s["binaries_built"], s["binaries_run"], s["passed"], s["failed"], s["not_run"]), (3, 2, 1, 1, 1))
        self.assertEqual(s["unexpected"], [])
        self.assertEqual(len(s["known_still_failing"]), 1)

    def test_unknown_failure_exits_one_and_names_the_test(self):
        r = self.run_runner("skip p/slow sleeps\n")
        self.assertEqual(r.returncode, 1)
        self.assertIn("FAILED p/bad bad_margin", r.stdout)
        self.assertIn("margin 0 is not > 0", r.stdout)

    def test_known_failure_that_passes_is_reported(self):
        r = self.run_runner("known p/good a frob-x-2 was failing\nknown p/bad bad_margin frob-x-1 tracked\nskip p/slow sleeps\n")
        self.assertEqual(r.returncode, 1)
        self.assertIn("KNOWN FAILURE NOW PASSES p/good a", r.stdout)

    def test_jobs_above_envelope_refused(self):
        r = subprocess.run([sys.executable, str(RUNNER), "--artifacts", str(self.artifacts), "--root", str(self.d),
                            "--jobs", "9", "--log-dir", str(self.d / "logs")], capture_output=True, text=True)
        self.assertEqual(r.returncode, 2)


if __name__ == "__main__":
    os.environ.pop("RUST_TEST_THREADS", None)
    unittest.main(verbosity=2)
