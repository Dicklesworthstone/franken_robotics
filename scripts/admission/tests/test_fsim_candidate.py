#!/usr/bin/env python3
"""Real immutable Git inputs for the pre-admission path, without Cargo or network."""

import argparse
import contextlib
import io
import itertools
import json
import os
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path
from unittest.mock import patch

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

    def test_ast_mod_completeness_catches_broken_mod_on_git_tree(self):
        self.write("crates/fs-scenario/src/lib.rs", "pub mod kitchen;\npub mod intact;\n")
        self.write("crates/fs-scenario/src/intact.rs", "pub fn ok() {}\n")
        self.write("crates/fs-mbd-material/src/lowering_services.rs", "// present\n")
        broken = self.commit(self.old)
        self.write("crates/fs-scenario/src/kitchen/mod.rs", "pub fn k() {}\n")
        fixed = self.commit(broken)
        for rev, count in ((broken, 1), (fixed, 0)):
            errors = probe.ast_mod_completeness_errors(
                self.repo, rev, probe.inventory(self.repo, rev)
            )
            self.assertEqual(len(errors), count)
            if count:
                self.assertIn("kitchen.rs", errors[0])

    def test_large_batch_uses_seekable_input_and_preserves_blob_order(self):
        # Use two real objects and many paths sharing them. Both directions
        # exceed a pipe buffer without creating thousands of fixture files.
        bodies = ("// " + "x" * 1024 + "\n", "// λ\nmod late;\n")
        for i, body in enumerate(bodies):
            self.write(f"crates/sample{i}/src/lib.rs", body)
        tree = probe.inventory(self.repo, self.commit(self.old))
        roots = [f"crates/repeated{i}/src/lib.rs" for i in range(2048)]
        files = {
            p: tree[f"crates/sample{i % 2}/src/lib.rs"] for i, p in enumerate(roots)
        }
        expected = "".join(files[p] + "\n" for p in roots).encode("ascii")
        self.assertGreater(len(expected), 65536)
        run_git = subprocess.check_output
        calls = []

        def inspect_batch(argv, **kwargs):
            # Inspect before running Git so a return to duplex pipes fails
            # deterministically even on hosts where communicate() can hang.
            self.assertNotIn("input", tuple(kwargs))
            request = kwargs["stdin"]
            self.assertTrue(request.seekable())
            self.assertEqual(request.tell(), 0)
            self.assertEqual(request.read(), expected)
            request.seek(0)
            self.assertEqual(kwargs["timeout"], 30)
            calls.append(argv[-2:])
            return run_git(argv, **kwargs)

        with patch.object(subprocess, "check_output", new=inspect_batch):
            actual = list(probe._root_sources(self.repo, files, roots))
        self.assertEqual(calls, [["cat-file", "--batch"]])
        self.assertEqual(actual, [(p, bodies[i % 2]) for i, p in enumerate(roots)])

    def test_scan_all_roots_and_resolve_only_the_attached_attributes(self):
        self.complete()
        for i in range(130):
            self.write(f"crates/a{i}/src/lib.rs", "// ok\n")
        src = "crates/z/src/"
        self.write(
            src + "main.rs",
            '''
            const HELP: &str = r#"
            mod string_example;
            "#;
            /* nested /* inner */
            mod commented;
            */
            pub mod outer { pub mod present; mod absent; }
            #[path = "elsewhere.rs"] mod relocated;
            #[cfg(test)]
            mod testing;
            pub(crate) mod
                broken;
            mod ambiguous;
            #[path = "missing.rs"]
            mod explicit;
            ''',
        )
        for name in ("outer/present.rs", "elsewhere.rs", "ambiguous.rs", "ambiguous/mod.rs"):
            self.write(src + name, "// ok\n")
        rev = self.commit(self.old)
        self.write(src + "broken.rs", "// uncommitted\n")
        errors = probe.ast_mod_completeness_errors(
            self.repo, rev, probe.inventory(self.repo, rev)
        )
        self.assertEqual(len(errors), 4, errors)
        for path in ("outer/absent.rs", "broken.rs", "ambiguous.rs", "missing.rs"):
            self.assertTrue(any(src + path in e for e in errors), errors)

    def test_external_manifest_must_exist_at_the_sibling_pin(self):
        manifest = '[dependencies]\nfeature = { path = "../frankensim/crates/extra" }\n'
        self.write("crates/extra/Cargo.toml", '[package]\nname = "extra"\n')
        for rev in (self.old, self.commit(self.old)):
            missing = probe._extract_missing_sibling_paths(
                manifest, self.root / "consumer", {self.repo: rev}
            )
            self.assertEqual(missing, ("../frankensim/crates/extra",) if rev == self.old else ())

    def test_live_solve_uses_committed_core_lock_and_stack(self):
        self.complete()
        self.write("franken-stack.lock", 'toolchain = "nightly-2026-08-31"\n')
        self.write(
            "Cargo.lock",
            '[[package]]\nname = "asupersync"\nversion = "0.7.0"\n'
            '[[package]]\nname = "serde_json"\nversion = "1.0.154"\n',
        )
        probe.git(self.repo, "add", "--", "franken-stack.lock")
        rev = self.commit(self.old)
        self.write("Cargo.lock", "dirty\n")
        self.write("franken-stack.lock", "dirty\n")
        plan = probe.solve_live_stack(self.repo)
        self.assertTrue(plan["coherent"], plan["h1_obstruction_cores"])
        self.assertEqual(plan["h0_candidate_tuple"]["CORE"]["commit"], rev)
        self.assertEqual(plan["sibling_count"], 0)
        self.assertTrue(plan["protected_lock_sha256_unchanged"])
        self.assertEqual((self.repo / "Cargo.lock").read_text(), "dirty\n")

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
        self.assertEqual(
            probe.result_phase({k: v for k, v in codes.items() if k != "candidate.resolve"}),
            "candidate.locked",
        )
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
    @staticmethod
    def candidate(fd, distance, *versions):
        return probe.StalkCandidate(
            fd, fd, f"{distance:040x}", "nightly-2026-08-31",
            versions, ("1.0.154",), (), (), distance, "fast-forward", "consume", "M0",
        )

    def test_timeout_and_clause_fallback_reconsider_earlier_choices(self):
        a, b = "FD-ASUP", "FD-FSIM"
        stalks = {
            a: [self.candidate(a, 0, "0.6.2"), self.candidate(a, 5, "0.7.0")],
            b: [self.candidate(b, 0, "0.7.0")],
        }
        for options in ({}, {"wall_cap_s": 0}, {"clause_cap": 1}, {"force_topo_bisect": True}):
            with self.subTest(options=options):
                plan = probe.solve_compatibility_graph(stalks, **options)
                if options:
                    self.assertEqual(plan["solver_mode"], "topo-bisect")
                self.assertTrue(plan["coherent"])
                self.assertEqual(plan["commit_distance_l1"], 5)
                self.assertEqual(plan["h1_obstruction_cores"], [])
                self.assertEqual(plan["upstream_patch_prescriptions"], [])

    def test_deadline_during_propagation_restarts_with_fallback(self):
        graph = {
            fd: [self.candidate(fd, 1, "0.7.0")] for fd in ("FD-ASUP", "FD-FSIM")
        }
        with patch.object(probe.time, "monotonic", side_effect=[0, 0, 0, 11, 12]):
            plan = probe.solve_compatibility_graph(graph)
        self.assertEqual(plan["solver_mode"], "topo-bisect")
        self.assertEqual(plan["commit_distance_l1"], 2)

    def test_core_runtime_participates_in_shared_version_clause(self):
        graph = {
            "CORE": [self.candidate("CORE", 0, "0.7.0")],
            "FD-FSQL": [self.candidate("FD-FSQL", 0, "0.6.2")],
        }
        plan = probe.solve_compatibility_graph(graph)
        self.assertFalse(plan["coherent"])
        self.assertEqual(plan["h1_obstruction_cores"][0]["members"], ["CORE", "FD-FSQL"])
        graph["FD-FSQL"].append(self.candidate("FD-FSQL", 7, "0.7.0"))
        self.assertEqual(probe.solve_compatibility_graph(graph)["commit_distance_l1"], 7)

    def test_three_way_unsat_core_is_irreducible_and_ignores_free_sibling(self):
        graph = {
            fd: [self.candidate(fd, i, v) for i, v in enumerate(versions)]
            for fd, versions in (
                ("FD-ASUP", ("a", "b")), ("FD-FSIM", ("b", "c")), ("FD-FSQL", ("a", "c"))
            )
        }
        graph["FD-FT"] = [self.candidate("FD-FT", 0)]
        for fallback in (False, True):
            plan = probe.solve_compatibility_graph(graph, force_topo_bisect=fallback)
            self.assertFalse(plan["coherent"])
            core, = plan["h1_obstruction_cores"]
            self.assertEqual(core["members"], ["FD-ASUP", "FD-FSIM", "FD-FSQL"])
            for fd in core["members"]:
                smaller = {k: v for k, v in graph.items() if k != fd}
                self.assertTrue(probe.solve_compatibility_graph(smaller)["coherent"])

    def test_weighted_solver_matches_exhaustive_assignment_cost(self):
        weights = {"FD-ASUP": 7, "FD-FSIM": 2, "FD-FSQL": 3}
        for versions in itertools.product(("a", "b", None), repeat=3):
            graph = {
                fd: [
                    self.candidate(fd, 1, *([v] if v else [])),
                    self.candidate(fd, 3, "a"),
                    self.candidate(fd, 4, "b"),
                ]
                for fd, v in zip(weights, versions)
            }
            expected, commits = min(
                (
                    sum(weights[s.fd_id] * s.commit_distance for s in group),
                    tuple(s.commit for s in group),
                )
                for group in itertools.product(*graph.values())
                if len({v for s in group for v in s.asupersync_versions}) <= 1
            )
            for fallback in (False, True):
                plan = probe.solve_compatibility_graph(
                    graph, weights=weights, force_topo_bisect=fallback
                )
                chosen = plan["h0_candidate_tuple"]
                self.assertEqual(tuple(chosen[k]["commit"] for k in weights), commits)
                self.assertEqual(plan["weighted_distance"], expected)
                self.assertEqual(
                    plan["commit_distance_l1"], sum(v["commit_distance"] for v in chosen.values())
                )
                self.assertFalse(plan["h1_obstruction_cores"])

    def test_empty_domain_and_duplicate_runtime_are_not_admissible(self):
        fd = "FD-ASUP"
        same_version = probe._lock_versions(
            {"package": [
                {"name": "asupersync", "version": "0.7.0", "source": "registry"},
                {"name": "asupersync", "version": "0.7.0", "source": "git"},
            ]},
            "asupersync",
        )
        for candidates in (
            [],
            [self.candidate(fd, 0, "0.6.2", "0.7.0")],
            [self.candidate(fd, 0, *same_version)],
        ):
            plan = probe.solve_compatibility_graph({fd: candidates})
            self.assertFalse(plan["coherent"])
            self.assertEqual(plan["h1_obstruction_cores"][0]["members"], [fd])

    def test_admission_staging_rejects_repo_before_mkdir(self):
        with (
            patch.dict(os.environ, BIG_SCRATCH=str(_REPO_ROOT / "scripts")),
            self.assertRaisesRegex(ValueError, "outside"),
        ):
            probe.admission_scratch_dir()

    def test_read_only_cargo_commands_are_locked(self):
        commands = [
            line for line in Path(probe.__file__).with_suffix(".sh").read_text().splitlines()
            if " cargo " in line and any(f" cargo {sub} " in line for sub in ("metadata", "tree", "check"))
        ]
        self.assertGreaterEqual(len(commands), 4)
        for line in commands:
            self.assertIn("--locked", line.replace(";", " ").split())

    def test_missing_external_sibling_paths_caught_for_fd_fsym(self) -> None:
        repo = Path(tempfile.mkdtemp(dir=probe.pinned.scratch_base())) / "frankensympy"
        repo.mkdir()
        toml_text = (
            "[dependencies]\n"
            "fnp = { path = \"../franken_numpy-pin\" }\n"
            "fsci = { path = \"../frankenscipy-pin\" }\n"
            "# comment = { path = \"../ignored\" }\n"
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

    def test_module_layouts_handles_brackets_inside_attribute_strings_and_symlink_pins(self) -> None:
        rust_src = (
            '#[doc = "array [0]"]\n'
            'pub mod missing_secret_module;\n'
            '#[doc = "mod fake_inside_string; [1]"]\n'
            'pub mod visible_module;\n'
        )
        layouts = list(probe._module_layouts(rust_src, "src/"))
        self.assertEqual(
            layouts,
            [
                ("src/missing_secret_module.rs", "src/missing_secret_module/mod.rs"),
                ("src/visible_module.rs", "src/visible_module/mod.rs"),
            ],
        )

        # Symlinked repo root must resolve sibling_pins cleanly without false missing-sibling-pin-dir
        with tempfile.TemporaryDirectory(dir=probe.admission_scratch_dir()) as td:
            base = Path(td).resolve()
            real_ws = base / "real_ws"
            sib = real_ws / "sibling_pkg"
            sib.mkdir(parents=True)
            subprocess.run(["git", "-C", str(sib), "init", "-q"], check=True)
            subprocess.run(["git", "-C", str(sib), "config", "user.email", "t@t"], check=True)
            subprocess.run(["git", "-C", str(sib), "config", "user.name", "t"], check=True)
            (sib / "Cargo.toml").write_text('[package]\nname = "sibling_pkg"\nversion = "0.1.0"\n', encoding="utf-8")
            subprocess.run(["git", "-C", str(sib), "add", "."], check=True)
            subprocess.run(["git", "-C", str(sib), "commit", "-q", "-m", "init"], check=True)
            pin = subprocess.check_output(["git", "-C", str(sib), "rev-parse", "HEAD"], text=True).strip()
            consumer_real = real_ws / "consumer"
            consumer_real.mkdir()
            link_ws = base / "link_ws"
            link_ws.symlink_to(real_ws)
            cargo_txt = '[package]\nname = "c"\nversion = "0.1.0"\n[dependencies]\nsib = { path = "../sibling_pkg" }\n'
            missing = probe._extract_missing_sibling_paths(
                cargo_txt,
                link_ws / "consumer",
                {sib.resolve(): pin},
            )
            self.assertEqual(missing, ())

    def test_dispatch_stages_envelope_guard_and_preserves_single_cargo_job(self) -> None:
        with tempfile.TemporaryDirectory(prefix="dispatch_stage_", dir=probe.admission_scratch_dir()) as td:
            stage = Path(td)
            (stage / "sample.txt").write_text("payload\n", encoding="utf-8")

            captured = {}

            def fake_remote(root, channel, eligible, deadline):
                captured["root"] = root
                return root / "results", 0

            with patch.object(probe.pinned, "remote", side_effect=fake_remote):
                probe.dispatch(stage, "nightly-2026-08-31", "w1", 9999999999.0)

            self.assertTrue((stage / "scripts/lib/envelope.sh").is_file())
            self.assertTrue((stage / "scripts/lib/envelope_guard.py").is_file())
            manifest_text = (stage / "inputs.sha256").read_text(encoding="utf-8")
            self.assertIn("scripts/lib/envelope.sh", manifest_text)
            self.assertIn("scripts/lib/envelope_guard.py", manifest_text)
            for line in manifest_text.splitlines():
                digest, rel = line.split("  ", 1)
                self.assertEqual(probe.pinned.sha((stage / rel).read_bytes()), digest, rel)

            # Verify staged envelope runs cleanly and env CARGO_BUILD_JOBS=1 overrides --cores 4.
            env = dict(os.environ, FROB_ENVELOPE_LOG_FILE=str(stage / "env.ndjson"))
            env.pop("FROB_REPO_ROOT", None)
            env.pop("E2E_REPO_ROOT", None)
            res = subprocess.run(
                [
                    "/bin/bash",
                    "-c",
                    'set -eo pipefail; export FROB_REPO_ROOT="$1"; '
                    'source "$1/scripts/lib/envelope.sh"; '
                    'frob_envelope_run --class E0 --cores 4 --mem-gib 15 --wall-s 30 '
                    '-- env CARGO_BUILD_JOBS=1 bash -eo pipefail -c \'printf "%s" "$CARGO_BUILD_JOBS"\'',
                    "_",
                    str(stage),
                ],
                cwd=stage,
                env=env,
                capture_output=True,
                text=True,
                timeout=30,
                check=False,
            )
            self.assertEqual(res.returncode, 0, res.stderr)
            self.assertEqual(res.stdout, "1")

        sh_text = (_REPO_ROOT / "scripts/admission/fsim_candidate.sh").read_text(encoding="utf-8")
        self.assertIn('export FROB_REPO_ROOT="$PWD"', sh_text)
        self.assertIn("source ./scripts/lib/envelope.sh", sh_text)
        self.assertIn("env CARGO_BUILD_JOBS=1 bash -eo pipefail -c probe", sh_text)

    def test_int_fsim_01_step_reaps_children_on_sigterm_and_enforces_mem_limit(self) -> None:
        from scripts.admission import int_fsim_01
        import shutil
        import signal
        import time

        with tempfile.TemporaryDirectory(prefix="int_fsim_01_", dir=probe.admission_scratch_dir()) as td:
            root = Path(td)
            # 1. Verify SIGTERM to supervisor reaps detached grandchild process group (Rule 4).
            wdir = root / "int_fsim_sigterm"
            wdir.mkdir()
            pid_file = wdir / "child.pid"
            pid_tmp = wdir / "child.pid.tmp"
            runner = (
                "import sys, pathlib, shutil; "
                "from unittest import mock; "
                f"sys.path.insert(0, {str(_REPO_ROOT)!r}); "
                "from scripts.admission import int_fsim_01; "
                "fake_usage = shutil._ntuple_diskusage(100 << 30, 10 << 30, 90 << 30); "
                "mock.patch.object(int_fsim_01.shutil, 'disk_usage', return_value=fake_usage).start(); "
                f"w = int_fsim_01.Worker(pathlib.Path({str(wdir)!r})); "
                f"w.step('hold', ['/bin/sh', '-c', 'printf \"%s\\n\" \"$$\" > {pid_tmp} && mv {pid_tmp} {pid_file}; sleep 60'], cwd=pathlib.Path({str(wdir)!r}), timeout=60)"
            )
            with subprocess.Popen([sys.executable, "-B", "-c", runner], stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True) as proc:
                deadline = time.monotonic() + 30.0
                while not pid_file.is_file() and time.monotonic() < deadline:
                    if proc.poll() is not None:
                        _, err_out = proc.communicate(timeout=5)
                        self.fail(f"supervisor exited early rc={proc.returncode}: {err_out}")
                    time.sleep(0.05)
                if not pid_file.is_file():
                    proc.kill()
                    _, err_out = proc.communicate(timeout=5)
                    self.fail(f"child did not write PID file within 30s (stderr={err_out!r})")
                child_pid = int(pid_file.read_text(encoding="utf-8").strip())
                proc.send_signal(signal.SIGTERM)
                rc = proc.wait(timeout=15)
            self.assertEqual(rc, 128 + signal.SIGTERM)
            time.sleep(0.2)
            with self.assertRaises(ProcessLookupError):
                os.kill(child_pid, 0)

            # 2. Verify mem_limit_bytes enforcement kills process exceeding cap with exit 137.
            wdir2 = root / "int_fsim_oom"
            wdir2.mkdir()
            fake_usage = shutil.disk_usage(root)._replace(free=90 << 30)
            with (
                patch.object(int_fsim_01.shutil, "disk_usage", return_value=fake_usage),
                patch.object(int_fsim_01, "tree_rss", return_value=(20 << 30, 20 << 30, "1")),
            ):
                w2 = int_fsim_01.Worker(wdir2)
                w2.step("oom", ["/bin/sh", "-c", "sleep 30"], cwd=wdir2, timeout=30, mem_limit_bytes=16 << 30)
            self.assertEqual(w2.steps["oom"]["exit"], 137)


if __name__ == "__main__":
    unittest.main()
