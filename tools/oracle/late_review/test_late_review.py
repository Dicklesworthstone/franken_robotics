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

    def test_cli_direct_execution_defs_root_coherence_ready_map_and_tally_bounds(self) -> None:
        import json
        import subprocess
        from tools.oracle.late_review.validate import _load_bead_ready_map

        # 1. Direct CLI invocation must work without ImportError.
        cli = subprocess.run(
            [sys.executable, str(REPO_ROOT / "tools/oracle/late_review/validate.py"), "--help"],
            capture_output=True,
            text=True,
            timeout=15,
            check=False,
        )
        self.assertEqual(cli.returncode, 0, cli.stderr)

        # 2. defs_root override propagates to coherence checks (including symlinked unit dirs).
        with tempfile.TemporaryDirectory(prefix="n00_32_defs_coh_") as td:
            scratch_defs = Path(td) / "defs"
            _symlink_defs_with_mutated_file(
                REPO_ROOT / "planning/fable/beads/defs",
                scratch_defs,
                "U40",
                "N40-10.md",
                "| GATE-WS-05 | M0: whole |",
                "| GATE-WS-05 | M0, M1: whole |",
            )
            c_mut = run_coherence_checks(REPO_ROOT, defs_root_override=scratch_defs)
            ws05 = [
                c
                for c in c_mut["checks"]
                if c.get("subject") == "GATE-WS-05" and c.get("kind") == "gate_milestones_n40_10_vs_toml"
            ]
            self.assertTrue(ws05 and not ws05[0]["pass"], f"defs_root mutation was ignored: {ws05}")

        # 3. _load_bead_ready_map fails closed on missing issues.jsonl, ignores cancelled blockers,
        #    and never lets a later tombstone shadow an active ready bead.
        with tempfile.TemporaryDirectory(prefix="n00_32_beads_") as td:
            fake_root = Path(td)
            ready_empty, present_empty = _load_bead_ready_map(fake_root)
            self.assertFalse(present_empty)
            self.assertEqual(ready_empty, {})

            (fake_root / ".beads").mkdir()
            rows = [
                {"id": "frob-blk", "status": "cancelled", "title": "[X-1] Cancelled blocker", "labels": [], "dependencies": []},
                {"id": "frob-live", "status": "open", "title": "[N99-01] Active", "labels": [], "dependencies": [{"type": "blocks", "depends_on_id": "frob-blk"}]},
                {"id": "frob-dead", "status": "tombstone", "title": "[N99-01] Tombstone", "labels": [], "dependencies": []},
            ]
            (fake_root / ".beads/issues.jsonl").write_text(
                "\n".join(json.dumps(r) for r in rows) + "\n", encoding="utf-8"
            )
            ready_map, present = _load_bead_ready_map(fake_root)
            self.assertTrue(present)
            self.assertTrue(ready_map["N99-01"]["is_ready"])
            self.assertEqual(ready_map["N99-01"]["id"], "frob-live")

        # 4. Exact digit-bounded tally check refuses "12 critical, ..." matching "2 critical, ...".
        with tempfile.TemporaryDirectory(prefix="n00_32_tally_") as td:
            rl_src = (REPO_ROOT / "docs/provenance/review_log.toml").read_text(encoding="utf-8")
            mutated_rl = rl_src.replace("2 critical, 19 major, 23 minor", "12 critical, 19 major, 23 minor", 1)
            self.assertNotEqual(mutated_rl, rl_src)
            bad_rl = Path(td) / "review_log.toml"
            bad_rl.write_text(mutated_rl, encoding="utf-8")
            rep = validate_late_review(REPO_ROOT, review_log_toml=bad_rl)
            self.assertTrue(
                any("review_log.toml round 19 findings missing exact tally" in e for e in rep["errors"]),
                rep["errors"],
            )

    def test_bool_as_int_and_unknown_or_empty_open_critical_bead_fail_closed(self) -> None:
        lr_src = (REPO_ROOT / "docs/provenance/late_review.toml").read_text(encoding="utf-8")
        with tempfile.TemporaryDirectory(prefix="n00_32_strict_") as td:
            tmp_root = Path(td)

            # 1. Booleans masquerading as integers in math_round or values_recomputed must be rejected.
            bool_round = lr_src.replace("math_round = 19", "math_round = true", 1)
            self.assertNotEqual(bool_round, lr_src)
            p1 = tmp_root / "bool_round.toml"
            p1.write_text(bool_round, encoding="utf-8")
            rep1 = validate_late_review(REPO_ROOT, late_review_toml=p1)
            self.assertFalse(rep1["ok"])
            self.assertTrue(any("invalid round numbers" in e for e in rep1["errors"]), rep1["errors"])

            bool_vr = lr_src.replace("mismatches = 0", "mismatches = false", 1)
            self.assertNotEqual(bool_vr, lr_src)
            p2 = tmp_root / "bool_vr.toml"
            p2.write_text(bool_vr, encoding="utf-8")
            rep2 = validate_late_review(REPO_ROOT, late_review_toml=p2)
            self.assertFalse(rep2["ok"])
            self.assertTrue(any("invalid values_recomputed" in e for e in rep2["errors"]), rep2["errors"])

            # 2. Open critical finding with unknown or empty `bead` must fail closed instead of skipping check.
            unknown_bead = lr_src.replace('bead = "N29b-20"', 'bead = "N99-DOES-NOT-EXIST"', 1)
            self.assertNotEqual(unknown_bead, lr_src)
            p3 = tmp_root / "unknown_bead.toml"
            p3.write_text(unknown_bead, encoding="utf-8")
            rep3 = validate_late_review(REPO_ROOT, late_review_toml=p3)
            self.assertFalse(rep3["ok"])
            self.assertTrue(
                any("not found in .beads/issues.jsonl" in e and "N99-DOES-NOT-EXIST" in e for e in rep3["errors"]),
                rep3["errors"],
            )

            empty_bead = lr_src.replace('bead = "N29b-20"', 'bead = ""', 1)
            p4 = tmp_root / "empty_bead.toml"
            p4.write_text(empty_bead, encoding="utf-8")
            rep4 = validate_late_review(REPO_ROOT, late_review_toml=p4)
            self.assertFalse(rep4["ok"])
            self.assertTrue(
                any("missing non-empty `bead` reference" in e for e in rep4["errors"]),
                rep4["errors"],
            )


if __name__ == "__main__":
    unittest.main()
