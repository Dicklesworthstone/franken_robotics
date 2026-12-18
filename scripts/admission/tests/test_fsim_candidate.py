"""Real immutable Git inputs for the pre-admission path, without Cargo or network."""

import argparse
import contextlib
import io
import json
import subprocess
import tempfile
import unittest
from pathlib import Path

import sys
_REPO_ROOT = Path(__file__).resolve().parents[3]
if str(_REPO_ROOT) not in sys.path:
    sys.path.insert(0, str(_REPO_ROOT))

from scripts.admission import fsim_candidate as probe


class CandidateTests(unittest.TestCase):
    def setUp(self):
        self.root = Path(
            tempfile.mkdtemp(prefix="frob-source-", dir=probe.pinned.scratch_base())
        )
        self.repo = self.root / "frankensim"
        # A tiny fixture object database. No branch, clone or checkout.
        subprocess.run(["git", "init", "--quiet", self.repo], check=True, timeout=20)
        self.write("Cargo.lock", '[[package]]\nname = "one"\nversion = "1.0.0"\n')
        self.write("Cargo.toml", "[workspace]\n")
        for crate, name in probe.MODULES:
            self.write(f"crates/{crate}/src/lib.rs", f"pub mod {name};\n")
        self.old = self.commit()

    def write(self, name, data):
        path = self.repo / name
        path.parent.mkdir(exist_ok=True, parents=True)
        path.write_text(data)

    def commit(self, parent=None):
        # All updates are confined to the generated test data in scratch.
        probe.git(self.repo, "add", "--", "Cargo.toml", "Cargo.lock", "crates")
        tree = probe.git(self.repo, "write-tree").decode().strip()
        parents = ["-p", parent] if parent else []
        sha = (
            probe.git(
                self.repo,
                "-c",
                "user.name=Fixture",
                "-c",
                "user.email=test@example.invalid",
                "commit-tree",
                tree,
                *parents,
                "-m",
                "fixture",
            )
            .decode()
            .strip()
        )
        probe.git(self.repo, "update-ref", "--no-deref", "HEAD", sha)
        self.assertFalse(probe.git(self.repo, "for-each-ref", "refs/heads"))
        return sha

    def complete(self):
        self.write("crates/fs-scenario/src/kitchen.rs", "// kitchen\n")
        self.write(
            "crates/fs-mbd-material/src/lowering_services/mod.rs", "// services\n"
        )
        return self.commit(self.old)

    def test_dirty_overlay_does_not_repair_original_both_rust_layouts(self):
        self.write("crates/fs-scenario/src/kitchen.rs", "// overlay\n")
        info, files = probe.source(self.repo, self.old, self.old)
        self.assertTrue(info["live_dirty"])
        errors = probe.module_errors(self.repo, self.old, files)
        self.assertEqual(len(errors), 2)
        self.assertIn("kitchen.rs", errors[0])
        self.assertIn("lowering_services/mod.rs", errors[1])
        new = self.complete()
        info, files = probe.source(self.repo, new, self.old)
        self.assertFalse(info["live_dirty"])
        self.assertEqual(info["relationship"], "fast-forward")
        self.assertEqual(probe.module_errors(self.repo, new, files), [])
        self.write("crates/fs-scenario/src/kitchen/mod.rs", "// collision\n")
        changed = self.commit(new)
        self.assertIn(
            "ambiguous",
            probe.module_errors(
                self.repo, changed, probe.inventory(self.repo, changed)
            )[0],
        )

    def test_moving_head_after_selection_cannot_change_export(self):
        chosen = self.complete()
        info, files = probe.source(self.repo, chosen, self.old)
        self.write("crates/fs-scenario/src/kitchen.rs", "// unrelated content\n")
        self.write("Cargo.lock", '[[package]]\nname="two"\nversion="1.0.0"\n')
        other = self.commit(self.old)
        self.assertEqual(probe.ancestry(self.repo, chosen, other), "divergence")
        archive = self.root / "chosen.tgz"
        probe.export(self.repo, chosen, archive, files)
        with self.assertRaisesRegex(ValueError, "source mismatch"):
            probe.verify_contents(archive, probe.inventory(self.repo, other))
        with self.assertRaisesRegex(ValueError, "Cargo.lock mismatch"):
            probe.source(self.repo, other, self.old, lock=info["lock_sha256"])
        with self.assertRaisesRegex(ValueError, "source tree mismatch"):
            probe.source(self.repo, other, self.old, tree=info["tree"])
        with self.assertRaisesRegex(ValueError, "full immutable"):
            probe.source(self.repo, "HEAD", self.old)

    def test_generated_identity_inputs_are_required(self):
        common = {"Cargo.toml", "Cargo.lock"}
        with self.assertRaisesRegex(ValueError, "dashboard.html"):
            probe.require_inputs("asupersync", common)
        for name in probe.BUILD_INPUTS:
            with self.assertRaisesRegex(ValueError, name):
                probe.require_inputs(
                    "frankensim", common.union(probe.BUILD_INPUTS) - {name}
                )

    def test_preflight_without_admission_or_prior_receipt(self):
        root = self.root / "robotics"
        root.mkdir()
        (root / "franken-stack.lock").write_text(
            '[[foundation]]\nid = "FD-FSIM"\ngit_rev = "' + self.old + '"\n'
        )
        candidate = self.complete()
        args = argparse.Namespace(
            candidate=candidate,
            tree=probe.object_id(self.repo, candidate, "tree"),
            lock_sha256=probe.pinned.sha((self.repo / "Cargo.lock").read_bytes()),
        )
        out = io.StringIO()
        with contextlib.redirect_stdout(out):
            probe.inspect(args, root)
        old, new = map(json.loads, out.getvalue().splitlines())
        self.assertEqual(len(old["module_errors"]), 2)
        self.assertEqual(new["module_errors"], [])
        self.assertFalse((root / "receipts").exists())
        self.assertEqual(probe.receipt_status(root), {"status": "absent"})
        before = probe.protected(root)
        (root / "receipts").mkdir()
        (root / "receipts/HEAD").write_text("a" * 64)
        (root / "receipts" / ("a" * 64 + ".json")).write_text("{}")
        self.assertNotEqual(before, probe.protected(root))
        with self.assertRaisesRegex(ValueError, "stack receipt digest mismatch"):
            probe.receipt_status(root)
        self.write("Cargo.toml", "[workspace]\nmembers=[]\n")
        args.candidate = self.commit()
        args.tree = probe.object_id(self.repo, args.candidate, "tree")
        with (
            contextlib.redirect_stdout(out),
            self.assertRaisesRegex(ValueError, "forward revision"),
        ):
            probe.inspect(args, root)


class ResolutionTests(unittest.TestCase):
    def closure(self):
        # Small Cargo metadata topology to exercise the resolver traversal.
        names = [
            "frob-fsim",
            "fs-mbd",
            "fs-contact",
            "fs-scenario",
            "fs-mbd-material",
            "fs-la",
        ]
        packages, nodes = [], []
        inputs = {"franken_robotics": set(), "frankensim": set()}
        for i, name in enumerate(names):
            repo = "franken_robotics" if i == 0 else "frankensim"
            path = "crates/" + name + "/Cargo.toml"
            inputs[repo].add(path)
            packages.append(
                {
                    "name": name,
                    "id": name,
                    "source": None,
                    "manifest_path": f"/job/{repo}/{path}",
                    "targets": [],
                }
            )
            nodes.append({"id": name, "dependencies": names[i + 1 : i + 2]})
        build = "crates/fs-la/build.rs"
        packages[-1]["targets"] = [{"src_path": "/job/frankensim/" + build}]
        inputs["frankensim"].add(build)
        metadata = {
            "workspace_root": "/job/franken_robotics",
            "packages": packages,
            "resolve": {"nodes": nodes},
        }
        return metadata, inputs

    def test_transitive_manifest_and_build_script_must_come_from_export(self):
        metadata, inputs = self.closure()
        nodes = metadata["resolve"]["nodes"]
        packages = metadata["packages"]
        self.assertEqual(
            probe.verify_closure(metadata, inputs),
            (sorted(p["name"] for p in packages), []),
        )
        for version in ("0.6.2", "0.7.0"):
            key = "asupersync@" + version
            packages.append({"name": "asupersync", "id": key, "source": "registry"})
            nodes.append({"id": key, "dependencies": []})
            nodes[1]["dependencies"].append(key)
        self.assertEqual(
            probe.verify_closure(metadata, inputs)[1],
            ["asupersync@0.6.2", "asupersync@0.7.0"],
        )
        for missing in ("crates/fs-la/build.rs", "crates/fs-la/Cargo.toml"):
            changed = {**inputs, "frankensim": inputs["frankensim"] - {missing}}
            with self.assertRaisesRegex(ValueError, missing):
                probe.verify_closure(metadata, changed)

    def test_summary_requires_real_features_and_the_unmodified_tested_lock(self):
        results = Path(
            tempfile.mkdtemp(prefix="frob-summary-", dir=probe.pinned.scratch_base())
        )
        metadata, inputs = self.closure()
        metadata["packages"].append(
            {"name": "asupersync", "id": "runtime", "source": "registry"}
        )
        nodes = metadata["resolve"]["nodes"]
        nodes.append({"id": "runtime", "dependencies": []})
        nodes[0]["dependencies"].append("runtime")
        (results / "candidate.locked.out").write_text(json.dumps(metadata))
        (results / "rustc.txt").write_text(
            "rustc test-nightly\nhost: x86_64-unknown-linux-gnu\n"
        )
        stages = [
            "original.stack",
            "original.locked",
            "original.locked-check",
            "candidate.stack",
            "candidate.locked",
            "candidate.tree",
            "candidate.cold",
            "candidate.warm",
        ]
        (results / "phases.tsv").write_text(
            "".join(
                f"{stage}\t{101 if stage == 'original.locked-check' else 0}\t1\n"
                for stage in stages
            )
        )
        (results / "original.locked-check.stderr").write_text("error: missing module\n")
        tree = results / "candidate.tree.out"
        final = results / "candidate.final.lock"
        for name in ("original", "candidate"):
            (results / (name + ".original.lock")).write_bytes(b"shared")
        records = {"franken_robotics": {"lock_sha256": probe.pinned.sha(b"shared")}}
        with contextlib.redirect_stdout(io.StringIO()):
            tree.write_text("frob-fsim v0.0.1 geometry,ledger,mode-remote,referee\n")
            with self.assertRaisesRegex(ValueError, "in-process referee"):
                probe.summarize(results, records, inputs)
            tree.write_text("frob-fsim v0.0.1 geometry,ledger,mode-inproc,referee\n")
            final.write_bytes(b"altered")
            with self.assertRaisesRegex(ValueError, "changed during locked"):
                probe.summarize(results, records, inputs)
            final.write_bytes(b"shared")
            self.assertEqual(
                probe.summarize(results, records, inputs), "locked-build-only"
            )

    def test_queue_bootstrap_and_cold_failures_are_separate(self):
        with self.assertRaisesRegex(RuntimeError, "no RCH worker"):
            probe.pinned.eligible_workers("nightly", [])
        self.assertEqual(probe.result_phase({}), "worker-unavailable")
        self.assertEqual(
            probe.failure(
                "original.stack",
                "error: cannot update the lock file Cargo.lock because --locked was passed",
            ),
            "Cargo rejected the lock before xtask",
        )
        codes = {
            "original.stack": 101,
            "original.locked": 101,
            "original.locked-check": 101,
            "candidate.stack": 101,
            "candidate.locked": 101,
            "candidate.locked-check": 101,
            "candidate.resolve": 101,
        }
        self.assertEqual(probe.result_phase(codes), "candidate.resolve")
        codes.update(
            {
                "candidate.resolve": 0,
                "candidate.relocked": 0,
                "candidate.tree": 0,
                "candidate.cold": 101,
            }
        )
        self.assertEqual(
            probe.result_phase(codes), "incomplete-candidate.resolved-stack"
        )
        codes["candidate.resolved-stack"] = 2
        self.assertEqual(probe.result_phase(codes), "candidate.cold")
        codes.update({"candidate.cold": 0, "candidate.warm": 0})
        self.assertEqual(probe.result_phase(codes), "disposable-lock-only")
        codes["candidate.locked"] = 0
        with self.assertRaisesRegex(ValueError, "unexpected disposable"):
            probe.result_phase(codes)
        for suffix in ("resolve", "resolved-stack", "relocked", "locked-check"):
            codes.pop("candidate." + suffix)
        self.assertEqual(probe.result_phase(codes), "stack-refused")
        codes["candidate.stack"] = 0
        self.assertEqual(probe.result_phase(codes), "locked-build-only")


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

            files_broken = probe.inventory(repo, rev_broken)
            errs_broken = probe.ast_mod_completeness_errors(repo, rev_broken, files_broken)
            self.assertEqual(len(errs_broken), 1)
            self.assertIn("kitchen.rs", errs_broken[0])

            (repo / "crates/fs-scenario/src/kitchen").mkdir()
            (repo / "crates/fs-scenario/src/kitchen/mod.rs").write_text("pub fn k() {}\n", encoding="utf-8")
            subprocess.run(["git", "add", "."], cwd=repo, check=True, timeout=15)
            subprocess.run(["git", "commit", "-q", "-m", "fixed"], cwd=repo, check=True, timeout=15)
            rev_fixed = subprocess.check_output(["git", "rev-parse", "HEAD"], cwd=repo, timeout=15).decode().strip()

            files_fixed = probe.inventory(repo, rev_fixed)
            errs_fixed = probe.ast_mod_completeness_errors(repo, rev_fixed, files_fixed)
            self.assertEqual(errs_fixed, [])

    def test_missing_external_sibling_paths_caught_for_fd_fsym(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            repo = Path(tmp) / "frankensympy"
            repo.mkdir()
            toml_text = (
                "[dependencies]\n"
                "fnp = { path = \"../franken_numpy-pin\" }\n"
                "fsci = { path = \"../frankenscipy-pin\" }\n"
            )
            missing = probe._extract_missing_sibling_paths(toml_text, repo)
            self.assertEqual(missing, ("../franken_numpy-pin", "../frankenscipy-pin"))

    def test_maxsat_finds_min_l1_coherent_global_section(self) -> None:
        stalks = {
            "FD-FSIM": [
                probe.StalkCandidate("FD-FSIM", "frankensim", "a" * 40, "nightly-2026-07-06", ("0.7.0",), ("1.0.154",), ("missing kitchen.rs",), (), 0, "on-pin", "consume-path", "M0"),
                probe.StalkCandidate("FD-FSIM", "frankensim", "b" * 40, "nightly-2026-08-31", ("0.7.0",), ("1.0.154",), (), (), 12, "fast-forward", "consume-path", "M0"),
                probe.StalkCandidate("FD-FSIM", "frankensim", "c" * 40, "nightly-2026-08-31", ("0.7.0",), ("1.0.154",), (), (), 40, "fast-forward", "consume-path", "M0"),
            ],
            "FD-FSQL": [
                probe.StalkCandidate("FD-FSQL", "frankensqlite", "d" * 40, "nightly-2026-08-31", ("0.6.2",), ("1.0.154",), (), (), 0, "on-pin", "consume", "M0"),
                probe.StalkCandidate("FD-FSQL", "frankensqlite", "e" * 40, "nightly-2026-08-31", ("0.7.0",), ("1.0.154",), (), (), 5, "fast-forward", "consume", "M0"),
            ],
            "FD-ASUP": [
                probe.StalkCandidate("FD-ASUP", "asupersync", "f" * 40, "nightly-2026-08-31", ("0.7.0",), ("1.0.154",), (), (), 0, "on-pin", "consume", "M0"),
            ],
        }
        plan = probe.solve_compatibility_graph(stalks)
        self.assertEqual(plan["schema"], probe.STACK_PLAN_SCHEMA)
        self.assertEqual(plan["solver_mode"], "maxsat-cdcl")
        self.assertTrue(plan["coherent"])
        self.assertEqual(plan["static_ast_rejected_count"], 1)
        self.assertEqual(plan["commit_distance_l1"], 17)
        h0 = plan["h0_candidate_tuple"]
        self.assertEqual(h0["FD-FSIM"]["commit"], "b" * 40)
        self.assertEqual(h0["FD-FSQL"]["commit"], "e" * 40)

    def test_planted_h1_unsat_nerve_extracts_minimal_obstruction_cores(self) -> None:
        stalks = {
            "FD-FSIM": [
                probe.StalkCandidate("FD-FSIM", "frankensim", "1" * 40, "nightly-2026-08-31", ("0.7.0",), ("1.0.154",), (), (), 0, "on-pin", "consume-path", "M0"),
            ],
            "FD-FSQL": [
                probe.StalkCandidate("FD-FSQL", "frankensqlite", "2" * 40, "nightly-2026-08-31", ("0.6.2",), ("1.0.154",), (), (), 0, "on-pin", "consume", "M0"),
            ],
            "FD-FMCP": [
                probe.StalkCandidate("FD-FMCP", "fastmcp_rust", "3" * 40, "nightly-2026-08-25", ("0.7.0",), ("1.0.154",), (), (), 0, "on-pin", "consume", "M0"),
            ],
            "FD-FSYM": [
                probe.StalkCandidate("FD-FSYM", "frankensympy", "4" * 40, "nightly-2026-08-31", (), (), (), ("../franken_numpy-pin",), 0, "on-pin", "build-time", "M0"),
            ],
        }
        plan = probe.solve_compatibility_graph(stalks)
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
                probe.StalkCandidate("FD-FSIM", "frankensim", "b" * 40, "nightly-2026-08-31", ("0.7.0",), ("1.0.154",), (), (), 1, "fast-forward", "consume-path", "M0"),
            ],
            "FD-ASUP": [
                probe.StalkCandidate("FD-ASUP", "asupersync", "f" * 40, "nightly-2026-08-31", ("0.7.0",), ("1.0.154",), (), (), 0, "on-pin", "consume", "M0"),
            ],
        }
        plan = probe.solve_compatibility_graph(stalks, clause_cap=0)
        self.assertEqual(plan["solver_mode"], "topo-bisect")
        self.assertTrue(plan["coherent"])
        self.assertTrue(plan["depgraph_salt_outside_repo"])
        self.assertFalse(str(probe.admission_scratch_dir()).startswith(str(_REPO_ROOT.resolve())))


if __name__ == "__main__":
    unittest.main()
