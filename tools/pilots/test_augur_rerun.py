#!/usr/bin/env python3
"""Build-free tests of augur_rerun.py's two control checks (BD-043).

A caught defect must have its own exit code; a missing file, a missing or failing
appender and unexpected output must be harness errors, never caught.

Run: python3 -B -m unittest tools.pilots.test_augur_rerun
"""

from __future__ import annotations

import hashlib
import os
import stat
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

TOOL = Path(__file__).resolve().parent / "augur_rerun.py"
CLEAN, CAUGHT, HARNESS = 0, 3, 2


def run(*args: str) -> subprocess.CompletedProcess[str]:
    return subprocess.run([sys.executable, "-B", str(TOOL), *args], capture_output=True, text=True, timeout=60)


class DigestCheck(unittest.TestCase):
    def setUp(self) -> None:
        self.dir = tempfile.TemporaryDirectory()
        self.path = Path(self.dir.name) / "archive.zip"
        self.path.write_bytes(b"recorded archive bytes")
        self.sha = hashlib.sha256(self.path.read_bytes()).hexdigest()

    def tearDown(self) -> None:
        self.dir.cleanup()

    def test_matching_digest_is_clean(self) -> None:
        out = run("digest-check", str(self.path), self.sha)
        self.assertEqual(out.returncode, CLEAN, out.stdout)

    def test_flipped_byte_is_caught(self) -> None:
        data = bytearray(self.path.read_bytes())
        data[len(data) // 2] ^= 0x01
        self.path.write_bytes(data)
        out = run("digest-check", str(self.path), self.sha)
        self.assertEqual(out.returncode, CAUGHT, out.stdout)
        self.assertTrue(out.stdout.startswith("caught: digest "), out.stdout)

    def test_missing_archive_is_a_harness_error(self) -> None:
        out = run("digest-check", str(self.path.with_name("absent.zip")), self.sha)
        self.assertEqual(out.returncode, HARNESS, out.stdout)
        self.assertNotIn("caught", out.stdout)


class AppendCheck(unittest.TestCase):
    """A stand-in appender prints what `pilots append-result` would print."""

    def setUp(self) -> None:
        self.dir = tempfile.TemporaryDirectory()
        self.base = Path(self.dir.name)

    def tearDown(self) -> None:
        self.dir.cleanup()

    def appender(self, stdout: str, code: int = 0) -> Path:
        path = self.base / "pilots"
        path.write_text(f"#!/bin/sh\nprintf '%s\\n' '{stdout}'\nexit {code}\n", encoding="utf-8")
        path.chmod(path.stat().st_mode | stat.S_IXUSR)
        return path

    def check(self, pilots: Path) -> subprocess.CompletedProcess[str]:
        return run("append-check", "--pilots", str(pilots), "--registry", str(self.base / "pilots.toml"),
                   "--root", str(self.base), "--record", "PILOT-PT-03", "--result",
                   str(self.base / "PILOT-PT-03.json"), "--field", "in_class_correct")

    def test_differs_on_the_planted_field_is_caught(self) -> None:
        out = self.check(self.appender(
            "differs (in_class_correct (exact): expected `676`, observed `675`)"))
        self.assertEqual(out.returncode, CAUGHT, out.stdout)
        self.assertIn("caught: PILOT-PT-03 differs (in_class_correct", out.stdout)

    def test_reproduced_is_not_caught(self) -> None:
        out = self.check(self.appender("reproduced"))
        self.assertEqual(out.returncode, CLEAN, out.stdout)

    def test_differs_on_another_field_is_a_harness_error(self) -> None:
        out = self.check(self.appender("differs (total_cases (exact): expected `901`, observed `900`)"))
        self.assertEqual(out.returncode, HARNESS, out.stdout)

    def test_suffix_colliding_field_name_is_a_harness_error_not_caught(self) -> None:
        pilots = self.appender(
            "differs (late_packet_cells_excluded (exact): expected `10`, observed `9`)"
        )
        out = run(
            "append-check",
            "--pilots",
            str(pilots),
            "--registry",
            str(self.base / "pilots.toml"),
            "--root",
            str(self.base),
            "--record",
            "PILOT-PT-06",
            "--result",
            str(self.base / "PILOT-PT-06.json"),
            "--field",
            "cells_excluded",
        )
        self.assertEqual(out.returncode, HARNESS, out.stdout)
        self.assertNotIn("caught:", out.stdout)

    def test_missing_appender_is_a_harness_error(self) -> None:
        out = self.check(self.base / "absent-pilots")
        self.assertEqual(out.returncode, HARNESS, out.stdout)
        self.assertNotIn("caught:", out.stdout)

    def test_failing_appender_is_a_harness_error(self) -> None:
        out = self.check(self.appender("differs (in_class_correct (exact): expected `676`, observed `675`)", 101))
        self.assertEqual(out.returncode, HARNESS, out.stdout)
        self.assertNotIn("caught:", out.stdout)


if __name__ == "__main__":
    unittest.main()
