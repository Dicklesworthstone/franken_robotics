#!/usr/bin/env python3
"""Unit & adversarial negative-control tests for tools/oracle/shadow_audit.py (RCB-04)."""
from __future__ import annotations

import sys
import tempfile
import unittest
from pathlib import Path

ORACLE_DIR = Path(__file__).resolve().parents[1]
if str(ORACLE_DIR) not in sys.path:
    sys.path.insert(0, str(ORACLE_DIR))

import shadow_audit  # noqa: E402


class ShadowAuditTests(unittest.TestCase):
    def setUp(self) -> None:
        self._td = tempfile.TemporaryDirectory(prefix="frob-shadow-audit-unit-")
        self.tmp = Path(self._td.name)
        self.repo_root = ORACLE_DIR.parents[1]

    def tearDown(self) -> None:
        self._td.cleanup()

    def test_live_repo_dossier_is_deterministic_and_stub_free(self) -> None:
        r1 = shadow_audit.run_shadow_audit(self.repo_root)
        r2 = shadow_audit.run_shadow_audit(self.repo_root)
        self.assertTrue(r1["ok"], f"unexpected errors: {r1['errors']}")
        self.assertEqual(r1["schema"], "frob.shadow-audit/1")
        self.assertEqual(r1["shadow_bead_count"], 23)
        self.assertGreaterEqual(r1["ready_for_central_verify"], 15)
        self.assertGreaterEqual(r1["has_explicit_delta"], 4)
        self.assertTrue(r1["check_owners_exact_six"])
        self.assertEqual(r1["dossier_sha256"], r2["dossier_sha256"])

    def test_nc1_forged_shadow_close_with_todo_macro_refused(self) -> None:
        stub_src = self.tmp / "stub.rs"
        stub_src.write_text("pub fn solve() -> u32 {\n    todo!()\n}\n", encoding="utf-8")
        test_rs = self.tmp / "t.rs"
        test_rs.write_text("#[test] fn ok() {}\n", encoding="utf-8")
        errs = shadow_audit.validate_shadow_claim(
            bead_key="BD-999",
            claimed_ready=True,
            source_paths=[stub_src],
            test_paths=[test_rs],
        )
        self.assertTrue(any("forged-shadow-close" in e and "stub macro" in e for e in errs))

    def test_nc1b_comment_or_string_mentioning_todo_is_not_false_positive(self) -> None:
        clean_src = self.tmp / "clean.rs"
        clean_src.write_text(
            '// Forbidden: todo!() or unimplemented!()\n'
            'pub const MSG: &str = "never write todo!()";\n'
            'pub fn solve() -> u32 { 42 }\n',
            encoding="utf-8",
        )
        self.assertEqual(shadow_audit.scan_live_stubs(clean_src), [])

    def test_nc2_self_certified_record_gate_refused(self) -> None:
        ok, msg = shadow_audit.verify_independent_gate_record(
            "sess-impl-42", ["sess-impl-42", "sess-helper-7"]
        )
        self.assertFalse(ok)
        self.assertIn("self-certified-gate-refused", msg)

        ok2, _ = shadow_audit.verify_independent_gate_record(
            "sess-independent-99", ["sess-impl-42", "sess-helper-7"]
        )
        self.assertTrue(ok2)

    def test_nc3_seventh_check_owner_refused(self) -> None:
        asm = (self.repo_root / "crates/xtask/src/assembly.rs").read_text(encoding="utf-8")
        mutated = asm.replace(
            '("check-stack", stack::verify::OWNED_RULES),',
            '("check-stack", stack::verify::OWNED_RULES),\n    ("check-extra", &[]),',
            1,
        )
        bad_asm = self.tmp / "assembly_seven.rs"
        bad_asm.write_text(mutated, encoding="utf-8")
        res = shadow_audit.run_shadow_audit(self.repo_root, assembly_path=bad_asm)
        self.assertFalse(res["ok"])
        self.assertTrue(any("check-owners-not-six" in e for e in res["errors"]))

    def test_nc4_empty_control_history_refused_when_m0_certified_claimed(self) -> None:
        empty_ch = self.tmp / "control_history.ndjson"
        empty_ch.write_text("", encoding="utf-8")
        res = shadow_audit.run_shadow_audit(
            self.repo_root, control_history_path=empty_ch, require_certified_m0=True
        )
        self.assertFalse(res["ok"])
        self.assertTrue(any("empty-control-history" in e for e in res["errors"]))

    def test_m0_certified_counts_passing_gate_parts_and_rejects_all_not_run(self) -> None:
        nonempty_ch = self.tmp / "control_history.ndjson"
        nonempty_ch.write_text('{"control":"NC-0001","outcome":"caught"}\n', encoding="utf-8")

        passing_gates = self.tmp / "gates_pass.toml"
        passing_gates.write_text(
            '[[gate]]\n'
            'id = "GATE-TEST-01"\n'
            '[[gate.part]]\n'
            'milestone = "M0"\n'
            'status = "pass"\n'
            'recorded = { date = "2026-12-28", session = "sess-audit-99", implemented_by = "sess-impl-42" }\n'
            '[[gate.part]]\n'
            'milestone = "M2"\n'
            'status = "not-run"\n',
            encoding="utf-8",
        )
        ok_res = shadow_audit.run_shadow_audit(
            self.repo_root,
            control_history_path=nonempty_ch,
            gates_toml_path=passing_gates,
            require_certified_m0=True,
        )
        self.assertTrue(ok_res["ok"], f"unexpected errors: {ok_res['errors']}")
        self.assertEqual(ok_res["gates_total"], 1)
        self.assertEqual(ok_res["gates_pass"], 1)

        not_run_gates = self.tmp / "gates_not_run.toml"
        not_run_gates.write_text(
            '[[gate]]\n'
            'id = "GATE-TEST-01"\n'
            '[[gate.part]]\n'
            'milestone = "M0"\n'
            'status = "not-run"\n',
            encoding="utf-8",
        )
        bad_res = shadow_audit.run_shadow_audit(
            self.repo_root,
            control_history_path=nonempty_ch,
            gates_toml_path=not_run_gates,
            require_certified_m0=True,
        )
        self.assertFalse(bad_res["ok"])
        self.assertEqual(bad_res["gates_pass"], 0)
        self.assertTrue(any("zero-passing-gates" in e for e in bad_res["errors"]))

    def test_scan_live_stubs_handles_comments_strings_and_all_delimiters(self) -> None:
        # Line comment containing `/*`, string containing `/*` or `//`, and brace/bracket stub forms.
        cases = [
            ("line_comment_slash_star.rs", '// src/*\npub fn f() { todo!() }\n', ["line_comment_slash_star.rs:2"]),
            ("string_slash_star.rs", 'pub const S: &str = "src/*";\npub fn f() { todo!() }\n', ["string_slash_star.rs:2"]),
            ("string_double_slash.rs", 'pub fn f() { let _ = "https://example.com"; todo!() }\n', ["string_double_slash.rs:1"]),
            ("brace_stub.rs", 'pub fn f() { todo!{} }\n', ["brace_stub.rs:1"]),
            ("bracket_stub.rs", 'pub fn f() { unimplemented![] }\n', ["bracket_stub.rs:1"]),
            ("nested_block_comment.rs", '/* outer /* inner */ todo!() */\npub fn f() { unimplemented!{} }\n', ["nested_block_comment.rs:2"]),
            ("escaped_quote_tuple.rs", "pub fn f() { let _ = ('\\'', '\"'); todo!() }\n", ["escaped_quote_tuple.rs:1"]),
            ("raw_string_clean.rs", 'pub const R: &str = r#"/* todo!() // unimplemented!{} "#;\npub fn ok() {}\n', []),
        ]
        for fname, content, expected in cases:
            p = self.tmp / fname
            p.write_text(content, encoding="utf-8")
            self.assertEqual(shadow_audit.scan_live_stubs(p), expected, fname)

    def test_shadow_audit_bead_lookup_anchor_cancelled_blockers_and_m0_part_fail(self) -> None:
        import sqlite3

        db = self.tmp / "shadow.db"
        con = sqlite3.connect(str(db))
        con.executescript(
            """
            CREATE TABLE issues (id TEXT PRIMARY KEY, status TEXT, title TEXT);
            CREATE TABLE dependencies (issue_id TEXT, depends_on_id TEXT, type TEXT);
            CREATE TABLE labels (issue_id TEXT, label TEXT);
            """
        )
        # Unrelated bead mentioning [BD-004] inserted first; real [BD-004] bead inserted second;
        # plus a cancelled blocker that must not count as open.
        con.execute("INSERT INTO issues VALUES ('frob-unrelated-1', 'open', '[X-1] Follow-up to [BD-004]')")
        con.execute("INSERT INTO issues VALUES ('frob-bd-004-real', 'open', '[BD-004] Real shadow bead')")
        con.execute("INSERT INTO issues VALUES ('frob-blk-cancelled', 'cancelled', '[X-2] Cancelled blocker')")
        con.execute("INSERT INTO dependencies VALUES ('frob-bd-004-real', 'frob-blk-cancelled', 'blocks')")
        con.commit()
        con.close()

        nonempty_ch = self.tmp / "ch.ndjson"
        nonempty_ch.write_text('{"control":"NC-0001","outcome":"caught"}\n', encoding="utf-8")
        # M0 failed while M2 passed must FAIL require_certified_m0!
        m0_fail_m2_pass = self.tmp / "gates_m0_fail.toml"
        m0_fail_m2_pass.write_text(
            '[[gate]]\n'
            'id = "GATE-TEST-02"\n'
            '[[gate.part]]\n'
            'milestone = "M0"\n'
            'status = "fail"\n'
            '[[gate.part]]\n'
            'milestone = "M2"\n'
            'status = "pass"\n',
            encoding="utf-8",
        )
        res = shadow_audit.run_shadow_audit(
            self.repo_root,
            db_path=db,
            control_history_path=nonempty_ch,
            gates_toml_path=m0_fail_m2_pass,
            require_certified_m0=True,
        )
        bd004 = next(row for row in res["beads"] if row["key"] == "BD-004")
        self.assertEqual(bd004["bead_id"], "frob-bd-004-real")
        self.assertEqual(bd004["open_blockers"], 0)
        self.assertFalse(res["ok"])
        self.assertEqual(res["gates_pass"], 0)
        self.assertTrue(any("failing-m0-gates" in e for e in res["errors"]), res["errors"])

    def test_m0_certified_rejects_incomplete_and_self_certified_gates(self) -> None:
        nonempty_ch = self.tmp / "ch2.ndjson"
        nonempty_ch.write_text('{"control":"NC-0001","outcome":"caught"}\n', encoding="utf-8")

        # 1 passing + 1 not-run M0 gate MUST fail require_certified_m0.
        partial = self.tmp / "gates_partial.toml"
        partial.write_text(
            '[[gate]]\n'
            'id = "GATE-OK"\n'
            '[[gate.part]]\n'
            'milestone = "M0"\n'
            'status = "pass"\n'
            'recorded = { date = "2026-12-28", session = "sess-audit", implemented_by = "sess-impl" }\n'
            '[[gate]]\n'
            'id = "GATE-PENDING"\n'
            '[[gate.part]]\n'
            'milestone = "M0"\n'
            'status = "not-run"\n',
            encoding="utf-8",
        )
        res_partial = shadow_audit.run_shadow_audit(
            self.repo_root,
            control_history_path=nonempty_ch,
            gates_toml_path=partial,
            require_certified_m0=True,
        )
        self.assertFalse(res_partial["ok"])
        self.assertEqual(res_partial["m0_gates_total"], 2)
        self.assertEqual(res_partial["m0_gates_unpassed"], 1)
        self.assertTrue(any("incomplete-m0-gates" in e for e in res_partial["errors"]), res_partial["errors"])

        # Self-certified passing M0 gate (session == implemented_by) MUST fail require_certified_m0.
        self_cert = self.tmp / "gates_self_cert.toml"
        self_cert.write_text(
            '[[gate]]\n'
            'id = "GATE-SELF"\n'
            '[[gate.part]]\n'
            'milestone = "M0"\n'
            'status = "pass"\n'
            'recorded = { date = "2026-12-28", session = "sess-same", implemented_by = "sess-same" }\n',
            encoding="utf-8",
        )
        res_self = shadow_audit.run_shadow_audit(
            self.repo_root,
            control_history_path=nonempty_ch,
            gates_toml_path=self_cert,
            require_certified_m0=True,
        )
        self.assertFalse(res_self["ok"])
        self.assertTrue(any("self-certified-m0-gates" in e for e in res_self["errors"]), res_self["errors"])

        # Missing recorded metadata on a passing M0 gate MUST also fail require_certified_m0.
        missing_rec = self.tmp / "gates_missing_rec.toml"
        missing_rec.write_text(
            '[[gate]]\n'
            'id = "GATE-UNREC"\n'
            '[[gate.part]]\n'
            'milestone = "M0"\n'
            'status = "pass"\n',
            encoding="utf-8",
        )
        res_unrec = shadow_audit.run_shadow_audit(
            self.repo_root,
            control_history_path=nonempty_ch,
            gates_toml_path=missing_rec,
            require_certified_m0=True,
        )
        self.assertFalse(res_unrec["ok"])
        self.assertTrue(any("self-certified-m0-gates" in e for e in res_unrec["errors"]), res_unrec["errors"])

    def test_check_owners_catches_arbitrary_name_and_stubs_catch_spaced_multiline_macros(self) -> None:
        asm = (self.repo_root / "crates/xtask/src/assembly.rs").read_text(encoding="utf-8")
        mutated = asm.replace(
            '("check-stack", stack::verify::OWNED_RULES),',
            '("check-stack", stack::verify::OWNED_RULES),\n    ("extra_owner", &[]),',
            1,
        )
        bad_asm = self.tmp / "assembly_nonprefix.rs"
        bad_asm.write_text(mutated, encoding="utf-8")
        ok, owners = shadow_audit.check_exact_six_owners(bad_asm)
        self.assertFalse(ok)
        self.assertIn("extra_owner", owners)

        # Commented-out 7th entry and a char literal `'"'` before CHECK_OWNERS must NOT cause false positives.
        commented = (
            "const _QUOTE: char = '\"';\n"
            + asm.replace(
                '("check-stack", stack::verify::OWNED_RULES),',
                '("check-stack", stack::verify::OWNED_RULES),\n    // ("check-fake", &[]),',
                1,
            )
        )
        ok_asm = self.tmp / "assembly_commented.rs"
        ok_asm.write_text(commented, encoding="utf-8")
        ok2, owners2 = shadow_audit.check_exact_six_owners(ok_asm)
        self.assertTrue(ok2, owners2)

        for fname, content, expected in (
            ("spaced_bang.rs", "pub fn f() {\n    todo ! ()\n}\n", ["spaced_bang.rs:2"]),
            ("comment_bang.rs", "pub fn f() {\n    todo/**/!()\n}\n", ["comment_bang.rs:2"]),
            ("multiline_bang.rs", "pub fn f() {\n    unimplemented!\n    ()\n}\n", ["multiline_bang.rs:2"]),
        ):
            p = self.tmp / fname
            p.write_text(content, encoding="utf-8")
            self.assertEqual(shadow_audit.scan_live_stubs(p), expected, fname)


if __name__ == "__main__":
    unittest.main()
