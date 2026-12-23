#!/usr/bin/env bash
# Build-free parser tests. Synthetic records below never enter the E2E logs.
set -euo pipefail
cd "$(dirname "${BASH_SOURCE[0]}")/../../.." || exit 2
# shellcheck source=scripts/lib/envelope.sh
source scripts/lib/envelope.sh

driver=scripts/e2e/upstream_fd_fmcp_01.sh
preview() {
  local output rc=0
  output=$(FROB_E2E_SEED=invalid "$BASH" "$driver" "$@") || rc=$?
  [[ $rc == 77 && $output == '[dry-run] upstream_fd_fmcp_01.sh' ]]
}
bad_args() {
  local rc=0
  "$BASH" "$driver" "$@" || rc=$?
  [[ $rc == 2 ]]
}
preview --dry-run
preview --phase pre --dry-run
E2E_DRY_RUN=1 preview --phase post
bad_args --phase ""
bad_args --phase
bad_args --phase typo
bad_args --phase pre --phase post
bad_args --unknown
E2E_PLANT_FAILURE=typo bad_args

scratch=$(frob_scratch_dir frob-fmcp-reader-tests)
mkdir -p "$scratch"
python3 -B - "$(mktemp -d "$scratch/reader.XXXXXXXX")" <<'PY'
import copy
import json
from pathlib import Path
import sys
import unittest

scratch = Path(sys.argv.pop())
sys.path.insert(0, "tests/upstream/FD-FMCP-01")
import probe


class ProbeReaders(unittest.TestCase):
    def test_implicit_phase_requires_the_known_pin_or_alignment(self):
        baseline = probe.read_toml(probe.HERE / "expected.toml")
        facts = dict(channel=baseline["observed"], revision=baseline["observed_at"],
                     toolchain=baseline["expected"])
        self.assertEqual(probe.phase_for_pin(facts, baseline), "pre")
        aligned = dict(facts, channel=facts["toolchain"], revision="a" * 40)
        self.assertEqual(probe.phase_for_pin(aligned, baseline), "post")
        for drift in [dict(facts, channel="nightly-2026-08-20"), dict(facts, revision="0" * 40)]:
            with self.assertRaises(ValueError):
                probe.phase_for_pin(drift, baseline)

    def test_raised_minimum_must_reach_the_facade_without_editing_the_pin(self):
        workspace = scratch / "minimum/fastmcp_rust"
        facade = workspace / "crates/fastmcp/Cargo.toml"
        facade.parent.mkdir(parents=True)
        original = '[workspace.package]\nrust-version = "1.100"\n'
        (workspace / "Cargo.toml").write_text(original)
        facade.write_text('[package]\nrust-version.workspace = true\n')
        self.assertEqual(probe.plant_msrv(workspace.parent / "raised", dict(msrv="1.100")), "1.200")
        self.assertEqual((workspace / "Cargo.toml").read_text(), original)
        facade.write_text('[package]\nrust-version = "1.100"\n')
        with self.assertRaisesRegex(ValueError, "does not inherit"):
            probe.plant_msrv(workspace.parent / "unaffected", dict(msrv="1.100"))

    def test_numeric_minimum(self):
        self.assertFalse(probe.compiler_supports("1.100", "rustc 1.99.0-nightly"))
        self.assertTrue(probe.compiler_supports("1.100", "rustc 1.100.0-nightly (abcdef 2026-08-30)"))
        self.assertFalse(probe.compiler_supports("1.100.1", "rustc 1.100.0"))
        self.assertFalse(probe.compiler_supports("1.200", "rustc 1.100.0-nightly"))
        with self.assertRaises(ValueError):
            probe.compiler_supports("1.100", "rustc nightly")

    def test_named_failure_requires_the_build_and_the_pin(self):
        baseline = probe.read_toml(probe.HERE / "expected.toml")
        facts = dict(channel=baseline["observed"], revision=baseline["observed_at"],
                     toolchain=baseline["expected"], msrv="1.100", asupersync="=0.6.2")
        digest = "f" * 64
        record = (f"FD-FMCP-01 probe_builds_on_t_honouring_rust_version revision={facts['revision']} "
                  f"asupersync=0.6.2 lock_sha256={digest} compiler=rustc 1.100.0-nightly")
        failure = ("test sibling_channel_equals_t ... FAILED\n"
                   f"{record}\n{probe.signature(facts)}\n"
                   "test result: FAILED. 0 passed; 1 failed; 0 ignored; 0 measured; 0 filtered out;\n")
        success = ("test sibling_channel_equals_t ... ok\n"
                   f"{record}\ntest result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out;\n")
        self.assertEqual(probe.check_fixture(facts, "pre", failure), digest)
        for bad in ["error: could not compile", "running 0 tests", success, failure * 2,
                    failure.replace(record, ""), failure.replace("rustc 1.100", "rustc 1.99"),
                    failure.replace(facts["revision"], "0" * 40, 1), failure.replace(digest, "bad"),
                    failure.replace("observed=", "unrelated="), failure.replace("0.6.2", "0.5.0")]:
            with self.assertRaises(ValueError):
                probe.check_fixture(facts, "pre", bad)
        with self.assertRaises(ValueError):
            probe.check_fixture(facts, "post", success)
        aligned = dict(facts, channel=facts["toolchain"])
        self.assertEqual(probe.check_fixture(aligned, "post", success), digest)
        with self.assertRaises(ValueError):
            probe.check_fixture(aligned, "post", success.replace(record, ""))
        with self.assertRaises(ValueError):
            probe.check_baseline(aligned, baseline)

    def test_probe_must_depend_directly_on_pinned_source_and_single_runtime(self):
        nodes = [{"id": "consumer", "dependencies": ["server"]},
                 {"id": "server", "dependencies": ["async"]}]
        facade = dict(name="fastmcp-rust", id="server", source=None,
                      manifest_path=str(scratch / "fastmcp_rust/crates/fastmcp/Cargo.toml"))
        runtime = dict(name="asupersync", version="0.6.2", id="async")
        metadata = dict(resolve=dict(root="consumer", nodes=nodes), packages=[facade, runtime])
        facts = dict(asupersync="=0.6.2")
        self.assertEqual(probe.check_graph(metadata, scratch, facts), "0.6.2")
        for packages in [[dict(facade, source="registry"), runtime],
                         [dict(facade, manifest_path="other/Cargo.toml"), runtime],
                         [facade, runtime, dict(runtime, version="0.5.0")],
                         [facade, dict(runtime, version="0.5.0")], [facade]]:
            with self.assertRaises(ValueError):
                probe.check_graph(dict(metadata, packages=packages), scratch, facts)
        for i in (0, 1):
            unused = copy.deepcopy(metadata)
            unused["resolve"]["nodes"][i]["dependencies"] = []
            with self.assertRaises(ValueError):
                probe.check_graph(unused, scratch, facts)

    def test_other_dependency_errors_do_not_count(self):
        finding = dict(rule="asup.v0_5_0", path="surface/frob-mcp/Cargo.toml",
                       subject="frob-mcp -> fastmcp-rust -> asupersync@0.5.0")
        report = dict(schema="frob.xtask.report/1", check="check-deps", ok=False, findings=[finding])
        self.assertTrue(probe.registry_package_is_refused(report))
        for key in finding:
            wrong = dict(report, findings=[dict(finding, **{key: "something else"})])
            self.assertFalse(probe.registry_package_is_refused(wrong))
        for bad in [dict(report, ok=True), dict(report, check="check-stack"), dict(report, findings=[])]:
            self.assertFalse(probe.registry_package_is_refused(bad))

    def test_doctor_matches_the_registered_item(self):
        row = dict(id="FD-FMCP-01", status="landed")
        section = dict(status="ok", findings=[], items=[row])
        probe.check_doctor({"result": {"upstream": section}}, "landed")
        for bad in [dict(section, status="skipped"), dict(section, items=[row, row]),
                    dict(section, items=[dict(row, id="FD-ASUP-01")]),
                    dict(section, items=[dict(row, status="adopted")])]:
            with self.assertRaises(ValueError):
                probe.check_doctor({"result": {"upstream": bad}}, "landed")

    def test_stack_receipt_must_match_its_digest(self):
        digest, receipt = probe.read_receipt(probe.ROOT)
        self.assertEqual(receipt["schema"], "frob.stack-receipt/1")
        bad = scratch / "receipts"
        bad.mkdir()
        (bad / "HEAD").write_text(digest)
        (bad / (digest + ".json")).write_text(json.dumps(dict(receipt, toolchain="wrong")))
        with self.assertRaisesRegex(ValueError, "digest mismatch"):
            probe.read_receipt(scratch)

    def test_counts_do_not_combine_replays_or_malformed_scenarios(self):
        reports = scratch / "reports"
        with self.assertRaises(ValueError):
            probe.server_counts(reports)
        path = reports / "server-initialize-2026-10-12T12-00-00Z/checks.json"
        path.parent.mkdir(parents=True)
        checks = [dict(id="a", status="SUCCESS"), dict(name="b", status="WARNING"),
                  dict(id="c", status="FAILURE"), dict(id="d", status="INFO")]
        for bad in [[], {}, [None], [{"name": "c"}], [dict(id="a", status="unknown")], checks * 2]:
            path.write_text(json.dumps(bad))
            with self.assertRaises(ValueError):
                probe.server_counts(reports)
        path.write_text(json.dumps(checks))
        self.assertEqual(probe.server_counts(reports), dict(scenarios=1, total=4, SUCCESS=1,
                                                           WARNING=1, FAILURE=1, INFO=1))
        replay = reports / "server-initialize-2026-10-12T12-00-01Z/checks.json"
        replay.parent.mkdir()
        replay.write_bytes(path.read_bytes())
        with self.assertRaises(ValueError):
            probe.server_counts(reports)

    def test_argv_prohibition_cannot_mask_a_command(self):
        probe.verify_no_bypass()
        path = scratch / "scripts/admission/tests/toolchain_matrix_test.sh"
        path.parent.mkdir(parents=True)
        flag = "--ignore-" + "rust-version"
        assertion = f'assert "{flag}" not in r["argv"], r["argv"]'
        path.write_text(assertion)
        probe.verify_no_bypass(scratch)
        path.write_text(assertion + "\n" + "cargo build " + flag)
        with self.assertRaises(ValueError):
            probe.verify_no_bypass(scratch)


unittest.main(verbosity=2)
PY
