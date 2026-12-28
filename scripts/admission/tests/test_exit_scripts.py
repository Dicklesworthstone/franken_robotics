"""Regression tests for scripts/exit/* and admission helper bug fixes."""
from __future__ import annotations

import json
import os
import stat
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path
from unittest import mock

REPO_ROOT = Path(__file__).resolve().parents[3]
ADMISSION_DIR = REPO_ROOT / "scripts/admission"
EXIT_DIR = REPO_ROOT / "scripts/exit"
if str(ADMISSION_DIR) not in sys.path:
    sys.path.insert(0, str(ADMISSION_DIR))

import int_fsim_01


def _write_exec(path: Path, body: str) -> None:
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(body, encoding="utf-8")
    path.chmod(path.stat().st_mode | stat.S_IXUSR | stat.S_IXGRP | stat.S_IXOTH)


def _make_clean_exit_scratch(root: Path, *, extra_check_line: str = "") -> Path:
    """Create a minimal clean scratch repo with passing stubs for all 4 required checks."""
    for cid in ("firewall", "risk-review", "owner-calendar", "moonshot-cap"):
        _write_exec(
            root / "scripts/exit" / f"{cid}.sh",
            f"""#!/usr/bin/env bash
printf '{{"blocks":[],"check":"{cid}","milestone":"'"$1"'","section":"ok","warnings":[]}}\\n'
""",
        )
    checks_toml = """schema = "frob.exitchecks/1"

[[check]]
id = "firewall"
owner = "N40-07"
step = 5
command = "scripts/exit/firewall.sh"
since = "M0"
after = ""

[[check]]
id = "risk-review"
owner = "N41-01"
step = 9
command = "scripts/exit/risk-review.sh"
since = "M0"
after = ""

[[check]]
id = "owner-calendar"
owner = "N40-35"
step = 10
command = "scripts/exit/owner-calendar.sh"
since = "M0"
after = ""

[[check]]
id = "moonshot-cap"
owner = "N10a-02"
step = 11
command = "scripts/exit/moonshot-cap.sh"
since = "M0"
after = ""
""" + extra_check_line
    (root / "scripts/exit/checks.toml").write_text(checks_toml, encoding="utf-8")
    return root


class ExitReviewScriptTests(unittest.TestCase):
    def test_review_help_exits_zero(self) -> None:
        proc = subprocess.run(
            ["bash", str(EXIT_DIR / "review.sh"), "--help"],
            capture_output=True,
            text=True,
            timeout=20,
        )
        self.assertEqual(proc.returncode, 0, proc.stderr)
        self.assertIn("usage: scripts/exit/review.sh", proc.stdout)

    def test_review_step1_rc03_session_prefix_whitespace_empty_and_no_glob(self) -> None:
        with tempfile.TemporaryDirectory() as td:
            root = _make_clean_exit_scratch(Path(td))
            review = str(EXIT_DIR / "review.sh")

            # Negative: session: prefix, whitespace, and empty reviewer must all exit 3
            for reviewer, imps in [
                ("session:alice", "alice"),
                ("alice", "session:alice"),
                (" alice ", "alice"),
                ("", "alice"),
                ("   ", "alice"),
                ("session:", "alice"),
            ]:
                proc = subprocess.run(
                    [
                        "bash",
                        review,
                        "M0",
                        "--root",
                        str(root),
                        "--reviewer",
                        reviewer,
                        "--implementers",
                        imps,
                        "--out-dir",
                        str(root / "out_rc03"),
                        "--fast-check",
                        "--json",
                    ],
                    capture_output=True,
                    text=True,
                    timeout=20,
                )
                self.assertEqual(proc.returncode, 3, f"{reviewer!r} vs {imps!r}: {proc.stdout} {proc.stderr}")

            # Negative glob control: file named "bob" in CWD must not match `--implementers "*"`
            cwd_dir = Path(td) / "cwd"
            cwd_dir.mkdir()
            (cwd_dir / "bob").write_text("x", encoding="utf-8")
            proc_ok = subprocess.run(
                [
                    "bash",
                    review,
                    "M0",
                    "--root",
                    str(root),
                    "--reviewer",
                    "bob",
                    "--implementers",
                    "*,session:alice",
                    "--out-dir",
                    str(root / "out_ok"),
                    "--fast-check",
                    "--json",
                ],
                cwd=str(cwd_dir),
                capture_output=True,
                text=True,
                timeout=20,
            )
            self.assertEqual(proc_ok.returncode, 0, proc_ok.stderr)
            self.assertEqual(json.loads(proc_ok.stdout)["verdict"], "exited")

    def test_review_fast_check_malformed_warnings_non_utf8_and_bad_checks_toml(self) -> None:
        with tempfile.TemporaryDirectory() as td:
            root = _make_clean_exit_scratch(Path(td))
            review = str(EXIT_DIR / "review.sh")

            # Check returning warnings: null must record attached-check-not-run (exit 3), not crash (exit 1)
            _write_exec(
                root / "scripts/exit/firewall.sh",
                '#!/usr/bin/env bash\nprintf \'{"blocks":[],"check":"firewall","milestone":"M0","section":"ok","warnings":null}\\n\'\n',
            )
            proc = subprocess.run(
                [
                    "bash",
                    review,
                    "M0",
                    "--root",
                    str(root),
                    "--reviewer",
                    "bob",
                    "--out-dir",
                    str(root / "out_null_warn"),
                    "--fast-check",
                    "--json",
                ],
                capture_output=True,
                text=True,
                timeout=20,
            )
            self.assertEqual(proc.returncode, 3, proc.stderr)
            rec = json.loads(proc.stdout)
            self.assertTrue(any("attached-check-not-run" in b["reason"] for b in rec["blocks"]))

            # Check emitting invalid UTF-8 bytes must also exit 3 with attached-check-not-run
            _write_exec(
                root / "scripts/exit/firewall.sh",
                "#!/usr/bin/env bash\nprintf '\\xff\\xfe'\n",
            )
            proc_utf8 = subprocess.run(
                [
                    "bash",
                    review,
                    "M0",
                    "--root",
                    str(root),
                    "--reviewer",
                    "bob",
                    "--out-dir",
                    str(root / "out_utf8"),
                    "--fast-check",
                    "--json",
                ],
                capture_output=True,
                text=True,
                timeout=20,
            )
            self.assertEqual(proc_utf8.returncode, 3, proc_utf8.stderr)
            rec_utf8 = json.loads(proc_utf8.stdout)
            self.assertTrue(any("attached-check-not-run" in b["reason"] for b in rec_utf8["blocks"]))

            # Bad checks.toml rows (bool step, out-of-range step, invalid milestone M9 / M²) exit 3
            for bad_row in [
                'id = "bad"\nowner = "N00"\nstep = true\ncommand = "scripts/exit/firewall.sh"\nsince = "M0"\nafter = ""\n',
                'id = "bad"\nowner = "N00"\nstep = 99\ncommand = "scripts/exit/firewall.sh"\nsince = "M0"\nafter = ""\n',
                'id = "bad"\nowner = "N00"\nstep = 5\ncommand = "scripts/exit/firewall.sh"\nsince = "M9"\nafter = ""\n',
                'id = "bad"\nowner = "N00"\nstep = 5\ncommand = "scripts/exit/firewall.sh"\nsince = "M²"\nafter = ""\n',
            ]:
                bad_checks = root / "bad_checks.toml"
                bad_checks.write_text(f'schema = "frob.exitchecks/1"\n\n[[check]]\n{bad_row}', encoding="utf-8")
                proc_bad = subprocess.run(
                    [
                        "bash",
                        review,
                        "M0",
                        "--root",
                        str(root),
                        "--checks",
                        str(bad_checks),
                        "--out-dir",
                        str(root / "out_bad_toml"),
                        "--fast-check",
                        "--json",
                    ],
                    capture_output=True,
                    text=True,
                    timeout=20,
                )
                self.assertEqual(proc_bad.returncode, 3, bad_row)

    def test_demo_step3_fast_check_rejects_null_fields_bad_milestone_and_bad_verbs_schema(self) -> None:
        with tempfile.TemporaryDirectory() as td:
            root = Path(td)
            (root / "registries").mkdir(parents=True)
            (root / "registries/verbs.toml").write_text(
                'schema = "frob.verbs/1"\n[[verb]]\nname = "doctor"\n', encoding="utf-8"
            )
            runs_null = root / "runs_null.json"
            runs_null.write_text(
                json.dumps([{"demo_id": None, "command": None, "cli_passed": True, "mcp_reachable": False}]),
                encoding="utf-8",
            )
            env = dict(os.environ, FROB_DEMO_STEP3_FAST_CHECK="1")
            env.pop("FROB_EXIT_REVIEW_BIN", None)
            demo_sh = str(EXIT_DIR / "demo-step3.sh")

            # Null demo_id / command must fail closed (exit 3), never blocks=[]
            p1 = subprocess.run(
                ["bash", demo_sh, "M0", "--root", str(root), "--runs", str(runs_null), "--json"],
                env=env,
                capture_output=True,
                text=True,
                timeout=20,
            )
            self.assertEqual(p1.returncode, 3, p1.stdout)

            # Out-of-range milestone M99 must exit 2
            p2 = subprocess.run(
                ["bash", demo_sh, "M99", "--root", str(root), "--runs", str(runs_null), "--json"],
                env=env,
                capture_output=True,
                text=True,
                timeout=20,
            )
            self.assertEqual(p2.returncode, 2, p2.stdout)

            # Valid run with wrong verbs.toml schema must exit 3 (not fail-open)
            runs_ok = root / "runs_ok.json"
            runs_ok.write_text(
                json.dumps([{"demo_id": "d1", "command": "frob doctor --json", "cli_passed": True, "mcp_reachable": False}]),
                encoding="utf-8",
            )
            (root / "registries/verbs.toml").write_text('schema = "wrong/1"\n[[verb]]\nname = "doctor"\n', encoding="utf-8")
            p3 = subprocess.run(
                ["bash", demo_sh, "M0", "--root", str(root), "--runs", str(runs_ok), "--json"],
                env=env,
                capture_output=True,
                text=True,
                timeout=20,
            )
            self.assertEqual(p3.returncode, 3, p3.stdout)

            # Positive control: valid schema + unreachable MCP verb emits demo-mcp-unreachable block
            (root / "registries/verbs.toml").write_text(
                'schema = "frob.verbs/1"\n[[verb]]\nname = "doctor"\n', encoding="utf-8"
            )
            p4 = subprocess.run(
                ["bash", demo_sh, "M0", "--root", str(root), "--runs", str(runs_ok), "--json"],
                env=env,
                capture_output=True,
                text=True,
                timeout=20,
            )
            self.assertEqual(p4.returncode, 0, p4.stderr)
            doc = json.loads(p4.stdout)
            self.assertEqual(len(doc["blocks"]), 1)
            self.assertIn("demo-mcp-unreachable", doc["blocks"][0]["reason"])

    def test_risk_review_passes_manifest_path_from_outside_repo(self) -> None:
        text = (EXIT_DIR / "risk-review.sh").read_text(encoding="utf-8")
        self.assertIn('--manifest-path "${REPO_ROOT}/Cargo.toml"', text)

    def test_close_audit_wrapper_uses_example_cli_and_integrates_with_review_sh(self) -> None:
        close_audit_sh = EXIT_DIR / "close-audit.sh"
        text = close_audit_sh.read_text(encoding="utf-8")
        self.assertNotIn("exec cargo test", text)
        self.assertIn('--manifest-path "${REPO_ROOT}/Cargo.toml"', text)
        self.assertIn("--example close_audit", text)

        # Arg validation without touching cargo
        p_help = subprocess.run(
            ["bash", str(close_audit_sh), "--help"],
            capture_output=True,
            text=True,
            timeout=20,
        )
        self.assertEqual(p_help.returncode, 0, p_help.stderr)
        self.assertIn("usage: scripts/exit/close-audit.sh", p_help.stdout)

        for bad_args in ([], ["M9"], ["M0", "--root"], ["M0", "--root", ""], ["M0", "--bogus"]):
            p_bad = subprocess.run(
                ["bash", str(close_audit_sh), *bad_args],
                capture_output=True,
                text=True,
                timeout=20,
            )
            self.assertEqual(p_bad.returncode, 2, f"{bad_args}: {p_bad.stdout} {p_bad.stderr}")

        with tempfile.TemporaryDirectory() as td:
            root = _make_clean_exit_scratch(
                Path(td),
                extra_check_line="""
[[check]]
id = "close-audit"
owner = "N38b-03"
step = 6
command = "scripts/exit/close-audit.sh"
since = "M0"
after = ""
""",
            )
            # Copy the real close-audit.sh wrapper into the scratch root so review.sh executes it.
            scratch_close_audit = root / "scripts/exit/close-audit.sh"
            _write_exec(scratch_close_audit, text)

            # Fake binary recording exact forwarded argv and emitting pure N40-05 JSON.
            args_log = root / "forwarded_args.json"
            fake_bin = root / "fake_close_audit_bin"
            _write_exec(
                fake_bin,
                f"""#!/usr/bin/env python3
import json, os, sys
with open({str(args_log)!r}, "w", encoding="utf-8") as fh:
    json.dump(sys.argv[1:], fh)
mode = os.environ.get("FAKE_MODE", "clean")
blocks = [] if mode == "clean" else [{{"detail": "planted self-close", "id": "BD-SYN-SELF", "reason": "self-closed"}}]
print(json.dumps({{
    "blocks": blocks,
    "check": "close-audit",
    "milestone": sys.argv[1],
    "report_path": "target/gauntlet/close_audit.json",
    "section": "## Close Audit (" + sys.argv[1] + ")\\n",
    "warnings": [],
}}, separators=(",", ":"), sort_keys=True))
""",
            )

            # 1. Direct wrapper invocation forwards CLI flags cleanly and emits pure JSON.
            env_clean = dict(os.environ, FROB_CLOSE_AUDIT_BIN=str(fake_bin), FAKE_MODE="clean")
            for k in ("FROB_CLOSE_AUDIT_ROOT", "FROB_CLOSE_AUDIT_EXPORT", "FROB_CLOSE_AUDIT_LOGS", "FROB_CLOSE_AUDIT_RECEIPTS", "FROB_CLOSE_AUDIT_OUT"):
                env_clean.pop(k, None)
            p_direct = subprocess.run(
                [
                    "bash",
                    str(close_audit_sh),
                    "M2",
                    "--root",
                    str(root),
                    "--export",
                    str(root / "issues.jsonl"),
                    "--out",
                    str(root / "out.json"),
                    "--json",
                ],
                env=env_clean,
                capture_output=True,
                text=True,
                timeout=20,
            )
            self.assertEqual(p_direct.returncode, 0, p_direct.stderr)
            self.assertEqual(json.loads(p_direct.stdout)["milestone"], "M2")
            self.assertEqual(
                json.loads(args_log.read_text(encoding="utf-8")),
                ["M2", "--root", str(root), "--export", str(root / "issues.jsonl"), "--out", str(root / "out.json"), "--json"],
            )

            # 2. Full review.sh --fast-check integration: clean close-audit -> exited (0).
            p_rev_ok = subprocess.run(
                [
                    "bash",
                    str(EXIT_DIR / "review.sh"),
                    "M0",
                    "--root",
                    str(root),
                    "--reviewer",
                    "bob",
                    "--out-dir",
                    str(root / "out_rev_ok"),
                    "--fast-check",
                    "--json",
                ],
                env=env_clean,
                capture_output=True,
                text=True,
                timeout=20,
            )
            self.assertEqual(p_rev_ok.returncode, 0, f"{p_rev_ok.stdout}\n{p_rev_ok.stderr}")
            rec_ok = json.loads(p_rev_ok.stdout)
            self.assertEqual(rec_ok["verdict"], "exited")
            self.assertIn("close-audit", rec_ok["checks_run"])

            # 3. Full review.sh --fast-check integration: finding in blocks[] -> not exited (3) with real reason (not attached-check-not-run).
            env_blk = dict(env_clean, FAKE_MODE="blocked")
            p_rev_blk = subprocess.run(
                [
                    "bash",
                    str(EXIT_DIR / "review.sh"),
                    "M0",
                    "--root",
                    str(root),
                    "--reviewer",
                    "bob",
                    "--out-dir",
                    str(root / "out_rev_blk"),
                    "--fast-check",
                    "--json",
                ],
                env=env_blk,
                capture_output=True,
                text=True,
                timeout=20,
            )
            self.assertEqual(p_rev_blk.returncode, 3, f"{p_rev_blk.stdout}\n{p_rev_blk.stderr}")
            rec_blk = json.loads(p_rev_blk.stdout)
            self.assertEqual(len(rec_blk["blocks"]), 1)
            self.assertEqual(rec_blk["blocks"][0]["check"], "close-audit")
            self.assertEqual(rec_blk["blocks"][0]["id"], "BD-SYN-SELF")
            self.assertEqual(rec_blk["blocks"][0]["reason"], "self-closed")


class AdmissionHelperTests(unittest.TestCase):
    def test_int_fsim_01_guards(self) -> None:
        self.assertEqual(int_fsim_01.closure(None, ("frob-fsim",)), [])
        with mock.patch.object(
            int_fsim_01.subprocess,
            "run",
            return_value=subprocess.CompletedProcess(["ps"], 0, stdout="rustc --crate-name\n", stderr=""),
        ):
            self.assertEqual(int_fsim_01.crate_of(12345), "rustc")

    def test_toolchain_matrix_rejects_leading_zero_flags_and_trailing_newline_receipt(self) -> None:
        harness = str(ADMISSION_DIR / "toolchain_matrix.sh")
        for bad_args in [
            ["--timeout-s", "00"],
            ["--mem-limit-gib", "00"],
            ["--mem-limit-gib", "08"],
            ["--jobs", "00"],
            ["--min-free-gib", "00"],
        ]:
            proc = subprocess.run(
                ["bash", harness, *bad_args],
                capture_output=True,
                text=True,
                timeout=20,
            )
            self.assertEqual(proc.returncode, 2, f"{bad_args}: {proc.stderr}")

        # --_exec-cell must stop lingering grandchildren on normal exit and exit promptly
        with tempfile.TemporaryDirectory() as td:
            meta = Path(td) / "meta.json"
            out = Path(td) / "out.log"
            proc = subprocess.run(
                [
                    "bash",
                    harness,
                    "--_exec-cell",
                    "--timeout-s",
                    "10",
                    "--mem-limit-bytes",
                    "0",
                    "--meta-out",
                    str(meta),
                    "--output-out",
                    str(out),
                    "--",
                    "bash",
                    "-c",
                    "(sleep 20; echo late) & exit 0",
                ],
                capture_output=True,
                text=True,
                timeout=8,
            )
            self.assertEqual(proc.returncode, 0, proc.stderr)
            self.assertEqual(json.loads(meta.read_text(encoding="utf-8"))["exit"], 0)

    def test_qty_coupling_rejects_trailing_newline_rev(self) -> None:
        proc = subprocess.run(
            ["bash", str(ADMISSION_DIR / "qty_coupling.sh"), "--rev", ("a" * 40) + "\n"],
            capture_output=True,
            text=True,
            timeout=20,
        )
        self.assertEqual(proc.returncode, 3, proc.stderr)

    def test_fsim_candidate_sh_preserves_pipefail_and_sync_stderr(self) -> None:
        text = (ADMISSION_DIR / "fsim_candidate.sh").read_text(encoding="utf-8")
        self.assertIn("bash -eo pipefail -c probe", text)
        self.assertNotIn("2> >(tee", text)

    def test_check_robot_dynamics_read_capture_rejects_non_object_and_bool_count(self) -> None:
        # Exercise read_capture directly via a minimal fake model without requiring mujoco.
        import importlib.util
        import types

        fake_mujoco = types.SimpleNamespace(FatalError=RuntimeError)
        fake_np = types.SimpleNamespace()
        with mock.patch.dict(sys.modules, {"mujoco": fake_mujoco, "numpy": fake_np}):
            spec = importlib.util.spec_from_file_location(
                "check_robot_dynamics_nomj", ADMISSION_DIR / "check_robot_dynamics.py"
            )
            assert spec is not None and spec.loader is not None
            mod = importlib.util.module_from_spec(spec)
            spec.loader.exec_module(mod)

        fake_model = types.SimpleNamespace(nbody=2, nv=1)
        row = {"name": "bot", "commit": "abc"}
        with tempfile.TemporaryDirectory() as td:
            p_arr = Path(td) / "arr.bin"
            p_arr.write_bytes(b"[]\n" + b"\x00" * 8)
            with self.assertRaises(ValueError):
                mod.read_capture(p_arr, "fd", fake_model, row, "m", "c", 1, "3.0", "bin")

            p_bool = Path(td) / "bool.bin"
            header = {
                "schema": "frob.oracle.fixture/1",
                "kind": "oracle",
                "oracle": "mujoco-c-f64",
                "pin": "3.0",
                "native_sha256": "bin",
                "fixture_kind": "fd",
                "robot": "bot",
                "model_commit": "abc",
                "count": True,
                "units": "SI",
            }
            p_bool.write_bytes((json.dumps(header) + "\n").encode("utf-8") + b"\x00" * 8)
            with self.assertRaises(ValueError):
                mod.read_capture(p_bool, "fd", fake_model, row, "m", "c", 1, "3.0", "bin")


if __name__ == "__main__":
    unittest.main()
