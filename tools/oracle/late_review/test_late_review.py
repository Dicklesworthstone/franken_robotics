#!/usr/bin/env python3
"""Unit & negative-control test suite for N00-32 (`tools/oracle/late_review/`).

Covers:
1. Live execution of all 66 mechanisms in `recompute.py` and `coherence.py` (D0 determinism).
2. Full schema, oracle-parity, review_log Round 19/20, and ready-bead validation in `validate.py`.
3. All three N00-32 negative controls of the review process in isolated scratch copies:
   - `wrong-constant`: mutate N39b-34 sign-test guard constant (`17 of 24` -> `15 of 24`).
   - `flipped-sign`: mutate N22c-45 `held_work_bound` scalar formula (`+ F²·h²` -> `- F²·h²`).
   - `gate-two-milestones`: assign two milestones (`M0` and `M1`) to single-milestone gate `GATE-WS-05`.
   Asserts ALL THREE (3/3 >= 2 required by N00-32) are caught deterministically!
"""

from __future__ import annotations

import os
import sys
import tempfile
import unittest
from pathlib import Path

REPO_ROOT = Path(__file__).resolve().parents[3]
if str(REPO_ROOT) not in sys.path:
    sys.path.insert(0, str(REPO_ROOT))

from tools.oracle.late_review.coherence import run_coherence_checks
from tools.oracle.late_review.recompute import run_recomputations
from tools.oracle.late_review.validate import validate_late_review


def _symlink_defs_with_mutated_file(
    src_defs: Path,
    dst_defs: Path,
    unit_dir: str,
    file_name: str,
    old_text: str,
    new_text: str,
) -> None:
    """Create an isolated scratch defs tree symlinking untouched files and mutating one file."""
    dst_defs.mkdir(parents=True, exist_ok=True)
    for entry in sorted(src_defs.iterdir()):
        if entry.name == unit_dir:
            u_dst = dst_defs / unit_dir
            u_dst.mkdir(parents=True, exist_ok=True)
            for f in sorted(entry.iterdir()):
                if f.name == file_name:
                    orig = f.read_text(encoding="utf-8")
                    mutated = orig.replace(old_text, new_text, 1)
                    if mutated == orig:
                        raise AssertionError(f"failed to mutate {unit_dir}/{file_name}")
                    (u_dst / f.name).write_text(mutated, encoding="utf-8")
                else:
                    os.symlink(f, u_dst / f.name)
        else:
            os.symlink(entry, dst_defs / entry.name)


class LateReviewOracleTests(unittest.TestCase):
    def test_recompute_covers_all_66_mechanisms_deterministically(self) -> None:
        defs = REPO_ROOT / "planning/fable/beads/defs"
        r1 = run_recomputations(defs)
        r2 = run_recomputations(defs)
        self.assertEqual(r1["mechanisms_covered"], 66)
        self.assertGreaterEqual(r1["total_recomputed"], 66)
        self.assertEqual(r1["total_mismatches"], 30)
        self.assertEqual(r1, r2, "recompute.py must be D0 deterministic")

    def test_coherence_covers_all_66_mechanisms_deterministically(self) -> None:
        c1 = run_coherence_checks(REPO_ROOT)
        c2 = run_coherence_checks(REPO_ROOT)
        self.assertEqual(c1["mechanisms_checked"], 66)
        self.assertGreaterEqual(c1["total_checks"], 400)
        self.assertEqual(c1["disagreement_count"], 2)
        self.assertEqual(c1, c2, "coherence.py must be D0 deterministic")

    def test_live_repo_validation_passes(self) -> None:
        report = validate_late_review(REPO_ROOT)
        self.assertTrue(report["ok"], f"Unexpected validation errors: {report['errors']}")
        self.assertEqual(report["mechanisms_reviewed"], 66)
        self.assertEqual(report["records_total"], 132)
        self.assertEqual(report["math_round"], 19)
        self.assertEqual(report["coherence_round"], 20)
        self.assertEqual(report["severity_counts"]["math"]["critical"], 2)
        self.assertEqual(report["severity_counts"]["coherence"]["critical"], 6)

    def test_plant_wrong_constant_is_caught(self) -> None:
        with tempfile.TemporaryDirectory(prefix="n00_32_wrong_const_") as td:
            scratch_defs = Path(td) / "defs"
            _symlink_defs_with_mutated_file(
                REPO_ROOT / "planning/fable/beads/defs",
                scratch_defs,
                "U39b",
                "N39b-34.md",
                "17 of 24 at 0.05",
                "15 of 24 at 0.05",
            )
            report = validate_late_review(REPO_ROOT, defs_root=scratch_defs)
            self.assertFalse(report["ok"], "wrong-constant plant must be caught")
            self.assertTrue(
                any("R01-01" in e for e in report["errors"]),
                f"expected R01-01 mismatch in errors, got {report['errors']}",
            )

    def test_plant_flipped_sign_is_caught(self) -> None:
        with tempfile.TemporaryDirectory(prefix="n00_32_flipped_sign_") as td:
            scratch_defs = Path(td) / "defs"
            _symlink_defs_with_mutated_file(
                REPO_ROOT / "planning/fable/beads/defs",
                scratch_defs,
                "U22c",
                "N22c-45.md",
                "F·v·h + F²·h²/(2·m_min)",
                "F·v·h - F²·h²/(2·m_min)",
            )
            report = validate_late_review(REPO_ROOT, defs_root=scratch_defs)
            self.assertFalse(report["ok"], "flipped-sign plant must be caught")
            self.assertTrue(
                any("R58-01" in e for e in report["errors"]),
                f"expected R58-01 mismatch in errors, got {report['errors']}",
            )

    def test_plant_gate_two_milestones_is_caught(self) -> None:
        with tempfile.TemporaryDirectory(prefix="n00_32_gate_2ms_") as td:
            scratch_gates = Path(td) / "gates.toml"
            orig = (REPO_ROOT / "registries/gates.toml").read_text(encoding="utf-8")
            anchor = 'id = "GATE-WS-05"'
            idx = orig.index(anchor)
            next_gate = orig.index("\n[[gate]]\n", idx)
            extra_part = '\n\n[[gate.part]]\nmilestone = "M1"\nstatus = "not-run"\n'
            mutated = orig[:next_gate] + extra_part + orig[next_gate:]
            scratch_gates.write_text(mutated, encoding="utf-8")

            report = validate_late_review(REPO_ROOT, gates_toml=scratch_gates)
            self.assertFalse(report["ok"], "gate-two-milestones plant must be caught")
            self.assertTrue(
                any("GATE-WS-05" in e and "gate_milestones" in e for e in report["errors"]),
                f"expected GATE-WS-05 milestone disagreement in errors, got {report['errors']}",
            )


if __name__ == "__main__":
    unittest.main()
