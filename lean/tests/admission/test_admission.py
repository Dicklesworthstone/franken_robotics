"""Unit tests of the pin, closure and report checks. Live proofs run in lean_admission.sh."""

import json
import os
import shutil
import subprocess
import sys
import tempfile
import tomllib
import unittest
from pathlib import Path

PROJECT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(PROJECT / "tools"))

import admission
import checker
import records


def scratch():
    base = os.environ.get("BIG_SCRATCH") or os.environ.get("TMPDIR") or "/tmp"
    return Path(tempfile.mkdtemp(prefix="frob-lean-test-", dir=base))


class Project(unittest.TestCase):
    def test_whitelist_initial_content(self):
        self.assertEqual(admission.check_whitelist(PROJECT),
                         ["propext", "Quot.sound", "Classical.choice"])
        project = scratch()
        shutil.copyfile(PROJECT / "axioms.whitelist", project / "axioms.whitelist")
        with (project / "axioms.whitelist").open("a") as stream:
            stream.write("Lean.trustCompiler\n")
        with self.assertRaisesRegex(ValueError, "whitelist"):
            admission.check_whitelist(project)

    def test_pins_agree(self):
        work = scratch()
        result = subprocess.check_output([PROJECT / "tools/pins.sh"], cwd=work, text=True, timeout=40)
        pins = json.loads(result)
        stack = tomllib.loads((PROJECT.parent / "franken-stack.lock").read_text())
        fln, = (f for f in stack["foundation"] if f["id"] == "FD-FLN")
        self.assertEqual(pins["franken_lean"], fln["git_rev"])
        self.assertEqual(pins["lean"], (PROJECT / "lean-toolchain").read_text().strip())
        self.assertEqual(pins["mathlib"],
                         tomllib.loads((PROJECT / "lakefile.toml").read_text())["require"][0]["rev"])
        # Run the same pins script against a scratch manifest. Only the data changes.
        manifest = work / "lake-manifest.json"
        changed = json.loads((PROJECT / "lake-manifest.json").read_text())
        for package in changed["packages"]:
            if package["name"] == "mathlib":
                package["rev"] = "0" * 40
        manifest.write_text(json.dumps(changed))
        run = subprocess.run([PROJECT / "tools/pins.sh", "--manifest", manifest],
                             cwd=work, capture_output=True, text=True, timeout=40)
        self.assertNotEqual(run.returncode, 0)
        self.assertIn("environment-mismatch", run.stderr)

    def test_gear_counterexample(self):
        ratio, effort, flow = 3, 2, 5
        self.assertEqual(-(ratio * effort) * flow + effort * (ratio * flow), 0)
        wrong = ratio * effort * flow + effort * (ratio * flow)
        self.assertEqual(wrong, 60)
        self.assertEqual(wrong % 2, 0)

    def test_registered_fixtures_match_the_live_procedures(self):
        registry = PROJECT.parent / "crates/frob-conformance/registry"
        rows = tomllib.loads((registry / "controls.toml").read_text())["control"]
        gates = tomllib.loads((PROJECT.parent / "registries/gates.toml").read_text())["gate"]
        for gate, expected in records.CONTROLS.items():
            spec, = (g for g in gates if g["id"] == gate)
            self.assertEqual(spec["tier"], ["G1:host"])
            self.assertEqual(spec["controls"], [code for code, _ in expected.values()])
            self.assertEqual(len([row for row in rows if gate in row["gate"]]), len(expected))
            for key, (code, reason) in expected.items():
                row, = (row for row in rows if row["id"] == code)
                self.assertEqual(row["target"], "annex:lean::" + key)
                self.assertEqual(row["expect"], "check fails with " + reason)
                self.assertEqual(row["gate"], [gate])
                self.assertEqual(row["kind"], "planted-input")
                file = key + ".lean" if key.startswith("PortTwin") else "admission_plants.toml"
                fixture = PROJECT / "tests/admission" / file
                self.assertEqual(PROJECT.parent / row["fixture"], fixture)
                self.assertTrue(fixture.is_file())


class CheckerProtocol(unittest.TestCase):
    def test_compiler_inputs_survive_relocation_but_not_source_drift(self):
        project = scratch()
        sources = checker.compiler_inputs(PROJECT)
        self.assertIn("Frob/Admission/Port.lean", sources)
        self.assertIn("tests/admission/PortTwinNativeDecide.lean", sources)
        self.assertIn("tools/Inspect.lean", sources)
        for relative in sources:
            target = project / relative
            target.parent.mkdir(parents=True, exist_ok=True)
            shutil.copyfile(PROJECT / relative, target)
        pins = admission.read_pins()
        compiler = {"host": "worker", "pins": pins, "sources": sources,
                    "manifest_sha256": sources["lake-manifest.json"]}
        checker.check_compiler(compiler, project, pins)
        port = project / "Frob/Admission/Port.lean"
        port.write_text(port.read_text().replace("-(r * e₂)", "(r * e₂)"))
        with self.assertRaisesRegex(ValueError, "sources"):
            checker.check_compiler(compiler, project, pins)

    def test_transfer_checks_only_the_exact_compiled_roots_and_type_mutant(self):
        compiled = scratch()
        roots = {}
        for mod in (admission.TRIVIAL, admission.PORT, *admission.TWINS):
            path = compiled / "artifacts" / admission.olean(mod)
            path.parent.mkdir(parents=True, exist_ok=True)
            path.write_text(mod)
            roots[mod] = checker.sha256(path)
        wrong = compiled / "port_twin_tampered.olean"
        wrong.write_text("mutated")
        compiler = {"roots": roots, "mutant": checker.sha256(wrong)}
        admission.check_transfer(compiled, compiler)
        with self.assertRaisesRegex(ValueError, "incomplete"):
            admission.check_transfer(compiled, {**compiler, "roots": {}})
        wrong.write_text("different")
        with self.assertRaisesRegex(ValueError, "sign mutation"):
            admission.check_transfer(compiled, compiler)
        (compiled / "artifacts" / admission.olean(admission.PORT)).write_text("different")
        with self.assertRaisesRegex(ValueError, "compiled root changed"):
            admission.check_transfer(compiled, compiler)

    def test_evidence_logs_measured_commands_and_requires_one_successful_verification(self):
        folder = scratch()
        calls = admission.Commands(folder, 10)
        argv = [sys.executable, "-B", "-c", "print(2 + 2)"]
        calls.run("verify", argv)
        record = records.command(folder, "verify")
        self.assertEqual(record["stdout"], "4\n")
        self.assertTrue(record["ts"].endswith("Z"))
        self.assertGreater(record["wall_ms"], 0)
        summary = {"proof_class": "Proved", "theorem": "frob_trivial", "pins": {"lean": "test"},
                   "binary_hash": "a" * 64, "capsule_sha256": "b" * 64, "environment_sha256": "c" * 64,
                   "host": "example", "axioms": [], "metrics": {"modules": 1}}
        result = records.proof_evidence(summary, calls.events)
        self.assertTrue(result["ok"])
        evidence = result["evidence"]
        self.assertEqual(evidence["identities"]["binary_hash"], summary["binary_hash"])
        self.assertEqual(evidence["claims"], ["proof"])
        self.assertEqual(evidence["commands"], [{k: record[k] for k in ("ts", "argv", "stage", "exit", "wall_ms")}])
        for events in ([], calls.events * 2, [{**calls.events[0], "exit": 1}]):
            with self.assertRaises(ValueError):
                records.proof_evidence(summary, events)

    def test_receipts_require_the_exact_import_graph_and_full_recheck(self):
        path = scratch() / "modules.ndjson"
        release = {"policy": "release", "attestable": True, "g1Eligible": True}
        common = {**release, "schema": "fln.check-olean.run-receipt/1"}
        policy = {**release, "k1Checked": 1, "checkerSelected": 1, "skipped": 0}
        first = {**common, "kind": "module", "module": "Base", "declarationsChecked": 1,
                 "prev": "0" * 64, "artifactRoot": "d" * 64, "rowHash": "1" * 64,
                 "checkerPolicy": policy}
        second = {**first, "module": "Port", "prev": first["rowHash"], "rowHash": "2" * 64}
        receipts = {"moduleRows": 2, "declarationsChecked": 2, "chain": "a" * 64}
        summary = {**common, **receipts, "kind": "summary", "prev": second["rowHash"]}

        def read(rows):
            path.write_text("".join(json.dumps(row) + "\n" for row in rows))
            checker.check_module_receipts(path, ["Port", "Base"], receipts)

        read([first, second, summary])
        for defect in ({"module": "Other"}, {"module": "Base"}, {"prev": "3" * 64},
                       {"checkerPolicy": {**policy, "skipped": 1}}, {"declarationsChecked": 2},
                       {"g1Eligible": False}):
            with self.subTest(defect=defect), self.assertRaises(ValueError):
                read([first, {**second, **defect}, summary])
        for rows in ([first, second], [first, second, summary, summary],
                     [first, second, {**summary, "chain": "4" * 64}]):
            with self.assertRaises(ValueError):
                read(rows)

    def test_semantic_verification_is_offline_and_binds_exact_files(self):
        directory = scratch()
        log = directory / "commands"
        log.mkdir()
        binary = directory / "fln"
        capsule = directory / "trivial.flncap"
        runtime = ("linux-vdso.so.1 (0x1)\nlibc.so.6 => /lib/x86_64-linux-gnu/libc.so.6 (0x2)\n"
                   "/lib64/ld-linux-x86-64.so.2 (0x3)\n")
        admission.write_json(log / "runtime.json",
                             {"argv": ["ldd", str(binary)], "stdout": runtime, "exit": 0})
        libs = checker.runtime_libraries(runtime)
        self.assertEqual(libs, ["/lib/x86_64-linux-gnu/libc.so.6", "/lib64/ld-linux-x86-64.so.2"])
        for invalid in ("", "libz.so => not found", "libz.so => /home/me/libz.so (0x3)"):
            with self.assertRaises(ValueError):
                checker.runtime_libraries(invalid)
        argv = checker.isolated_verifier(binary, capsule, checker.MAX_BYTES, libs)
        self.assertEqual(argv[0], "bwrap")
        self.assertEqual(argv.count("--ro-bind"), len(libs) + 2)
        self.assertTrue({"--clearenv", "--unshare-net", "--require-semantic"} <= set(argv))
        self.assertNotIn("--bind", argv)
        event = {"argv": argv, "exit": 0, "stdout": '{"status":"declarations_verified"}'}
        admission.write_json(log / "verify.json", event)
        result = records.check_verification(directory, "verify", binary, capsule, checker.MAX_BYTES)
        self.assertEqual(result["status"], "declarations_verified")
        for token in ("--unshare-net", "--require-semantic", "--clearenv", str(capsule)):
            bad = {**event, "argv": [arg for arg in argv if arg != token]}
            (log / "verify.json").write_text(json.dumps(bad))
            with self.assertRaisesRegex(ValueError, "argv"):
                records.check_verification(directory, "verify", binary, capsule, checker.MAX_BYTES)

    def test_second_host_must_differ_and_use_the_same_binary(self):
        run = scratch()
        (run / "peer").mkdir()
        metadata = {"host": "first", "primary": "first", "binary_hash": "a" * 64}
        summary = {"host": "first", "binary_hash": "a" * 64}
        path = run / "peer/peer.json"
        admission.write_json(path, metadata)
        with self.assertRaisesRegex(ValueError, "distinct"):
            records.check_peer(run, summary)
        path.write_text(json.dumps({**metadata, "host": "second", "binary_hash": "b" * 64}))
        with self.assertRaisesRegex(ValueError, "binary_hash"):
            records.check_peer(run, summary)

    def test_environment_control_requires_a_real_pin_change(self):
        directory = scratch()
        pin = tomllib.loads((PROJECT / "lakefile.toml").read_text())["require"][0]["rev"]
        manifest = {"packages": [{"name": "mathlib", "rev": pin}]}
        admission.write_json(directory / "summary.json", {"environment": {"mathlib": pin}})
        self.assertEqual(admission.environment_control(pin, directory, "0" * 40),
                         "environment-mismatch")
        self.assertEqual(records.control_reason(directory, "environment", admission.AXIOMS),
                         "environment-mismatch")
        (directory / "lake-manifest.json").write_text(json.dumps(manifest))
        self.assertIsNone(records.control_reason(directory, "environment", admission.AXIOMS))
        with self.assertRaisesRegex(ValueError, "altered Mathlib pin passed"):
            admission.environment_control(pin, scratch(), pin)

    def test_closure_includes_both_companions_and_rejects_duplicates(self):
        root = scratch()
        module = root / "Base.olean"
        for suffix in ("", ".server", ".private"):
            Path(str(module) + suffix).write_text("part" + suffix)
        row = {"module": "Base", "path": str(module), "split": True}
        seen = {}
        artifacts = root / "artifacts"
        count = checker.copy_closure({"closure": [row]}, artifacts, "Base", module, seen)
        self.assertEqual(count, 1)
        self.assertEqual((artifacts / "Base.olean.private").read_text(), "part.private")
        self.assertEqual((artifacts / "Base.olean.server").read_text(), "part.server")
        with self.assertRaisesRegex(ValueError, "duplicate"):
            checker.copy_closure({"closure": [row, row]}, artifacts, "Base", module, seen)
        with self.assertRaisesRegex(ValueError, "conflicting"):
            checker.copy_closure({"closure": [{**row, "split": False}]}, artifacts,
                                 "Base", module, seen)
        with self.assertRaisesRegex(ValueError, "invalid"):
            checker.copy_closure({"closure": [{**row, "module": "/escape"}]},
                                 artifacts, "Base", module, seen)

    def test_relative_artifact_uses_the_lake_working_directory(self):
        project = scratch()
        relative = Path(".lake/build/lib/lean/Base.olean")
        source = project / relative
        source.parent.mkdir(parents=True)
        source.write_text("base")
        closure = {"closure": [{"module": "Base", "path": str(relative), "split": False}]}
        artifacts = project / "artifacts"
        with self.assertRaisesRegex(ValueError, "missing Lake project"):
            checker.copy_closure(closure, artifacts, "Base", source, {})
        checker.copy_closure(closure, artifacts, "Base", source, {}, project=project)
        self.assertEqual((artifacts / "Base.olean").read_bytes(), source.read_bytes())

    def test_shared_modules_keep_separate_checking_roots(self):
        root = scratch()
        seen = {}
        rows = {}
        for name in ("Common", "TruePort", "WrongSign"):
            path = root / (name + ".olean")
            path.write_text(name)
            rows[name] = {"module": name, "path": str(path), "split": False}
        for name in ("TruePort", "WrongSign"):
            info = {"closure": [rows["Common"], rows[name]]}
            checker.copy_closure(info, root / "artifacts", name, Path(rows[name]["path"]), seen)
            checker.link_closure(info, root, name)
            self.assertEqual({f.name for f in (root / name).iterdir()},
                             {"Common.olean", name + ".olean"})
        self.assertEqual(len(seen), 3)
        self.assertTrue((root / "TruePort/Common.olean").samefile(root / "WrongSign/Common.olean"))

    def test_policy_requires_complete_independent_axiom_lists(self):
        def policy(axioms, **changes):
            info = {"axioms": axioms, "theorem": "law"}
            report = {"schema": "fln.why-trusts/1", "target": "law", "module": "Port",
                      "kind": "theorem", "axioms": axioms, "truncated": False,
                      "unresolvedTotal": 0, "visited": 6, **changes}
            return checker.authorize_seal(info, report, "Port", "law", admission.AXIOMS)

        self.assertIsNone(policy(["propext", "Quot.sound"]))
        with self.assertRaisesRegex(checker.PolicyRejected, "^policy: sorry$"):
            policy(["sorryAx"])
        with self.assertRaisesRegex(checker.PolicyRejected, "^policy: axiom$"):
            policy(["wrong_sign"])
        for name in ("law._native.native_decide.ax_1", "Lean.ofReduceBool", "Lean.trustCompiler"):
            with self.assertRaisesRegex(checker.PolicyRejected, "^policy: native_decide$"):
                policy(["propext", name])
        for overrides in ({"unresolvedTotal": 1}, {"truncated": True}, {"visited": 0},
                          {"target": "other"}, {"kind": "axiom"}, {"module": "Other"}):
            with self.assertRaises(ValueError):
                policy([], **overrides)
        with self.assertRaisesRegex(ValueError, "conflicting"):
            checker.authorize_seal({"theorem": "law", "axioms": ["sorryAx"]},
                                 {"schema": "fln.why-trusts/1", "target": "law", "module": "Port",
                                  "kind": "theorem", "axioms": [], "truncated": False,
                                  "unresolvedTotal": 0, "visited": 1},
                                 "Port", "law", admission.AXIOMS)

    def test_partial_or_integrity_only_cannot_pass(self):
        receipts = {"policy": "release", "attestable": True, "g1Eligible": True,
                    "moduleRows": 2, "declarationsChecked": 7, "chain": "a" * 64}
        report = {"schema": "fln.check-olean/1", "outcome": "complete", "authority": True,
                  "trust": "recheck", "policy": "release", "attestable": True,
                  "g1Eligible": True, "scope": "closed-module-set-declarations",
                  "modulesChecked": 2, "declarationsChecked": 7, "receipts": receipts,
                  "dependencyOrderDerived": True, "baseLogicalRoot": "b" * 64,
                  "resultLogicalRoot": "c" * 64}
        coverage = checker.checked_closure(report, 2)
        for change in ({"authority": False}, {"authority": 1}, {"outcome": "inconclusive"},
                       {"modulesChecked": 1}, {"declarationsChecked": 0}, {"policy": "compat-bench"},
                       {"receipts": {**receipts, "declarationsChecked": 6}}):
            with self.assertRaises(ValueError):
                checker.checked_closure({**report, **change}, 2)
        seal = {**coverage, "manifest_root": "a" * 64, "archive_digest": "e" * 64, "bytes": 123,
                "schema": "fln.seal-capsule/1", "outcome": "complete", "status": "sealed",
                "verification_method": "full_recomputation"}
        sealed = checker.sealed_capsule(seal, coverage, 123)
        verified = {**seal, "schema": "fln.verify-capsule/2", "status": "declarations_verified"}
        checker.verified_capsule(verified, sealed)
        for change in ({"status": "integrity_only"}, {"verification_method": "cached"},
                       {"manifest_root": "0" * 64}, {"declarations_verified": 0}):
            with self.assertRaises(ValueError):
                checker.verified_capsule({**verified, **change}, sealed)

    def test_tamper_requires_kernel_type_mismatch(self):
        report = {"schema": "fln.check-olean/1", "outcome": "error", "class": "kernel-rejection",
                  "authority": True, "policy": "release", "attestable": True,
                  "detail": "kernel rejected declaration (DefinitionTypeMismatch)"}
        self.assertEqual(checker.rejected_type(report), "kernel: type mismatch")
        for change in ({"class": "decode"}, {"class": "resource"}, {"class": "inconclusive"},
                       {"authority": False}, {"detail": "missing artifact"}):
            with self.assertRaises(ValueError):
                checker.rejected_type({**report, **change})

    def test_payload_flip_changes_exactly_one_proof_byte(self):
        root = scratch()
        module, capsule, flipped = root / "theorem", root / "capsule", root / "bad"
        module.write_bytes(b"theorem proof payload")
        capsule.write_bytes(b"header" + module.read_bytes() + b"footer")
        offset = checker.flip_payload(capsule, module, flipped, 1)
        self.assertGreaterEqual(offset, len(b"header"))
        self.assertLess(offset, len(b"header") + module.stat().st_size)
        diff = [i for i, (x, y) in enumerate(zip(capsule.read_bytes(), flipped.read_bytes(),
                                                 strict=True)) if x != y]
        self.assertEqual(diff, [offset])
        with self.assertRaisesRegex(ValueError, "locate"):
            checker.flip_payload(flipped, module, root / "unknown", 1)
        with self.assertRaises(ValueError):
            checker.rejected_payload({"schema": "fln.verify-capsule/2", "outcome": "error",
                                      "authority": False, "class": "resource"})

    def test_header_corruption_cannot_count_as_payload_rejection(self):
        run = scratch()
        directory = run / "INT-FLN-01"
        directory.mkdir()
        theorem = directory / "Trivial.olean"
        theorem.write_bytes(b"compiled proof")
        admission.write_json(directory / "summary.json",
                             {"environment": {"olean_sha256": checker.sha256(theorem)}})
        (run / "trivial.flncap").write_bytes(b"header" + theorem.read_bytes())
        (directory / "flipped.flncap").write_bytes(b"Header" + theorem.read_bytes())
        with self.assertRaisesRegex(ValueError, "incorrect payload mutation"):
            records.control_reason(directory, "payload", admission.AXIOMS)


if __name__ == "__main__":
    unittest.main()
