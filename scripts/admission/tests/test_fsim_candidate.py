#!/usr/bin/env python3
"""Unit & adversarial negative-control tests for scripts/admission/fsim_candidate.py (RCB-01)."""

from __future__ import annotations

import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

ADM_DIR = Path(__file__).resolve().parents[1]
REPO_ROOT = ADM_DIR.parents[1]
if str(ADM_DIR) not in sys.path:
    sys.path.insert(0, str(ADM_DIR))

import fsim_candidate as fc  # noqa: E402


class StackSolverTests(unittest.TestCase):
    def test_ast_mod_completeness_catches_broken_mod_on_git_tree(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            repo = Path(tmp) / "fake_sim"
            (repo / "crates/fs-scenario/src").mkdir(parents=True)
            (repo / "crates/fs-scenario/src/lib.rs").write_text(
                "pub mod kitchen;\npub mod intact;\n", encoding="utf-8"
            )
            (repo / "crates/fs-scenario/src/intact.rs").write_text(
                "pub fn ok() {}\n", encoding="utf-8"
            )
            subprocess.run(["git", "init", "-q"], cwd=repo, check=True, timeout=15)
            subprocess.run(["git", "config", "user.email", "t@example.com"], cwd=repo, check=True, timeout=15)
            subprocess.run(["git", "config", "user.name", "T"], cwd=repo, check=True, timeout=15)
            subprocess.run(["git", "add", "."], cwd=repo, check=True, timeout=15)
            subprocess.run(["git", "commit", "-q", "-m", "broken"], cwd=repo, check=True, timeout=15)
            rev_broken = subprocess.check_output(["git", "rev-parse", "HEAD"], cwd=repo, timeout=15).decode().strip()

            files_broken = fc.inventory(repo, rev_broken)
            errs_broken = fc.ast_mod_completeness_errors(repo, rev_broken, files_broken)
            self.assertEqual(len(errs_broken), 1)
            self.assertIn("kitchen.rs", errs_broken[0])

            # Fix by committing kitchen/mod.rs
            (repo / "crates/fs-scenario/src/kitchen").mkdir()
            (repo / "crates/fs-scenario/src/kitchen/mod.rs").write_text("pub fn k() {}\n", encoding="utf-8")
            subprocess.run(["git", "add", "."], cwd=repo, check=True, timeout=15)
            subprocess.run(["git", "commit", "-q", "-m", "fixed"], cwd=repo, check=True, timeout=15)
            rev_fixed = subprocess.check_output(["git", "rev-parse", "HEAD"], cwd=repo, timeout=15).decode().strip()

            files_fixed = fc.inventory(repo, rev_fixed)
            errs_fixed = fc.ast_mod_completeness_errors(repo, rev_fixed, files_fixed)
            self.assertEqual(errs_fixed, [])

    def test_missing_external_sibling_paths_caught_for_fd_fsym(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            repo = Path(tmp) / "frankensympy"
            repo.mkdir()
            toml_text = (
                '[dependencies]\n'
                'fnp = { path = "../franken_numpy-pin" }\n'
                'fsci = { path = "../frankenscipy-pin" }\n'
            )
            missing = fc._extract_missing_sibling_paths(toml_text, repo)
            self.assertEqual(missing, ("../franken_numpy-pin", "../frankenscipy-pin"))

    def test_maxsat_finds_min_l1_coherent_global_section(self) -> None:
        stalks = {
            "FD-FSIM": [
                fc.StalkCandidate("FD-FSIM", "frankensim", "a" * 40, "nightly-2026-07-06", ("0.7.0",), ("1.0.154",), ("missing kitchen.rs",), (), 0, "on-pin", "consume-path", "M0"),
                fc.StalkCandidate("FD-FSIM", "frankensim", "b" * 40, "nightly-2026-08-31", ("0.7.0",), ("1.0.154",), (), (), 12, "fast-forward", "consume-path", "M0"),
                fc.StalkCandidate("FD-FSIM", "frankensim", "c" * 40, "nightly-2026-08-31", ("0.7.0",), ("1.0.154",), (), (), 40, "fast-forward", "consume-path", "M0"),
            ],
            "FD-FSQL": [
                fc.StalkCandidate("FD-FSQL", "frankensqlite", "d" * 40, "nightly-2026-08-31", ("0.6.2",), ("1.0.154",), (), (), 0, "on-pin", "consume", "M0"),
                fc.StalkCandidate("FD-FSQL", "frankensqlite", "e" * 40, "nightly-2026-08-31", ("0.7.0",), ("1.0.154",), (), (), 5, "fast-forward", "consume", "M0"),
            ],
            "FD-ASUP": [
                fc.StalkCandidate("FD-ASUP", "asupersync", "f" * 40, "nightly-2026-08-31", ("0.7.0",), ("1.0.154",), (), (), 0, "on-pin", "consume", "M0"),
            ],
        }
        plan = fc.solve_compatibility_graph(stalks)
        self.assertEqual(plan["schema"], fc.STACK_PLAN_SCHEMA)
        self.assertEqual(plan["solver_mode"], "maxsat-cdcl")
        self.assertTrue(plan["coherent"])
        self.assertEqual(plan["static_ast_rejected_count"], 1)
        self.assertEqual(plan["commit_distance_l1"], 17)
        h0 = plan["h0_candidate_tuple"]
        self.assertEqual(h0["FD-FSIM"]["commit"], "b" * 40)
        self.assertEqual(h0["FD-FSQL"]["commit"], "e" * 40)

    def test_planted_h1_unsat_nerve_extracts_minimal_obstruction_cores(self) -> None:
        """Planted H^1 negative control: irreducible asupersync split + toolchain mismatch + absent pin dir."""
        stalks = {
            "FD-FSIM": [
                fc.StalkCandidate("FD-FSIM", "frankensim", "1" * 40, "nightly-2026-08-31", ("0.7.0",), ("1.0.154",), (), (), 0, "on-pin", "consume-path", "M0"),
            ],
            "FD-FSQL": [
                fc.StalkCandidate("FD-FSQL", "frankensqlite", "2" * 40, "nightly-2026-08-31", ("0.6.2",), ("1.0.154",), (), (), 0, "on-pin", "consume", "M0"),
            ],
            "FD-FMCP": [
                fc.StalkCandidate("FD-FMCP", "fastmcp_rust", "3" * 40, "nightly-2026-08-25", ("0.7.0",), ("1.0.154",), (), (), 0, "on-pin", "consume", "M0"),
            ],
            "FD-FSYM": [
                fc.StalkCandidate("FD-FSYM", "frankensympy", "4" * 40, "nightly-2026-08-31", (), (), (), ("../franken_numpy-pin",), 0, "on-pin", "build-time", "M0"),
            ],
        }
        plan = fc.solve_compatibility_graph(stalks)
        self.assertFalse(plan["coherent"])
        self.assertIsNone(plan["h0_candidate_tuple"])
        kinds = {c["kind"] for c in plan["h1_obstruction_cores"]}
        self.assertIn("asup.duplicate", kinds)
        self.assertIn("toolchain-mismatch", kinds)
        self.assertIn("missing-sibling-pin-dir", kinds)
        self.assertGreaterEqual(len(plan["upstream_patch_prescriptions"]), 3)

    def test_topo_bisect_fallback_and_outside_repo_staging(self) -> None:
        stalks = {
            "FD-FSIM": [
                fc.StalkCandidate("FD-FSIM", "frankensim", "b" * 40, "nightly-2026-08-31", ("0.7.0",), ("1.0.154",), (), (), 1, "fast-forward", "consume-path", "M0"),
            ],
            "FD-ASUP": [
                fc.StalkCandidate("FD-ASUP", "asupersync", "f" * 40, "nightly-2026-08-31", ("0.7.0",), ("1.0.154",), (), (), 0, "on-pin", "consume", "M0"),
            ],
        }
        plan = fc.solve_compatibility_graph(stalks, clause_cap=0)
        self.assertEqual(plan["solver_mode"], "topo-bisect")
        self.assertTrue(plan["coherent"])
        self.assertTrue(plan["depgraph_salt_outside_repo"])
        self.assertFalse(str(fc.admission_scratch_dir()).startswith(str(REPO_ROOT.resolve())))


if __name__ == "__main__":
    unittest.main()
