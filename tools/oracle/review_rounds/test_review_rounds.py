#!/usr/bin/env python3
"""Unit tests for N00-30 external review oracle, validator, and planted process controls."""
from __future__ import annotations

import os
import tempfile
import unittest
from pathlib import Path

from tools.oracle.review_rounds.recompute import check_planted_process_controls, run_all
from tools.oracle.review_rounds.validate import validate_external_review

REPO_ROOT = Path(__file__).resolve().parents[3]


def _stage_planted_defs(plant: str, dst: Path) -> Path:
    src_defs = REPO_ROOT / "planning/fable/beads/defs"
    dst_defs = dst / "defs"
    dst_defs.mkdir(parents=True, exist_ok=True)
    target_unit = {"wrong-constant": "U00", "undefined-symbol": "U12", "contradicted-dependency": "U10a"}[plant]
    target_file = {"wrong-constant": "N00-17.md", "undefined-symbol": "CARD-T-01.md", "contradicted-dependency": "SPEC-C-01.md"}[plant]
    for entry in sorted(src_defs.iterdir()):
        if entry.name == target_unit:
            u_dst = dst_defs / target_unit
            u_dst.mkdir(parents=True, exist_ok=True)
            for f in sorted(entry.iterdir()):
                if f.name == target_file:
                    orig = f.read_text(encoding="utf-8")
                    if plant == "wrong-constant":
                        mut = orig.replace("`max_trained_fraction(goal 10)` = 3/410", "`max_trained_fraction(goal 10)` = 7/410", 1)
                    elif plant == "undefined-symbol":
                        mut = orig.replace("Write D = 4 + ω₁² + ω₂² + ω₃²", "Write D = 4 + κ_r·(ω₁² + ω₂² + ω₃²)", 1)
                    else:
                        mut = orig.replace(
                            'deps: ["BD-025", "N10a-01", "STD-E2E", "STD-TEST"]',
                            'deps: ["BD-010", "BD-025", "N10a-01", "STD-E2E", "STD-TEST"]',
                            1,
                        )
                    assert mut != orig, f"failed to apply plant {plant}"
                    (u_dst / f.name).write_text(mut, encoding="utf-8")
                else:
                    os.symlink(f, u_dst / f.name)
        else:
            os.symlink(entry, dst_defs / entry.name)
    return dst_defs


class ReviewRoundsTests(unittest.TestCase):
    def test_live_recomputations_and_counterexamples(self) -> None:
        rep = run_all(REPO_ROOT / "planning/fable/beads/defs")
        self.assertTrue(rep["ok"], rep)
        self.assertGreaterEqual(rep["ka_checks_total"], 16)
        self.assertEqual(rep["ka_checks_passed"], rep["ka_checks_total"])
        self.assertGreaterEqual(rep["counterexamples_total"], 14)
        self.assertEqual(rep["counterexamples_reproduced"], rep["counterexamples_total"])
        self.assertEqual(rep["planted_process_hits"], [])

    def test_committed_external_review_valid_and_honestly_incomplete(self) -> None:
        rep = validate_external_review(REPO_ROOT, check_review_log=False)
        self.assertTrue(rep["ok"], rep["errors"])
        self.assertTrue(rep["negative_control_passed"])
        self.assertEqual(rep["rounds_recorded"], 4)
        self.assertEqual(rep["digests_verified"], rep["materials_total"])
        self.assertEqual(rep["materials_total"], 107)
        self.assertEqual(rep["findings_total"], 219)
        # All 51 critical findings are applied/closed (br comment 6760 & 6891 on frob-n00-30-71en;
        # ADR-TENFOLD-01 at 3e4b28a6; N00-KA/d9 at dfadf054e70814b0c29cf15fe30dbbd6656abb53).
        self.assertEqual(rep["critical_findings_open"], 0)
        # Deferred major findings (> stop_rule_max_major=3) still keep review_complete() false
        # until majors are resolved or an owner proceed decision is recorded.
        self.assertFalse(rep["review_complete"])

    def test_synthetic_clean_review_completes_and_open_critical_blocks(self) -> None:
        base_dir = Path(os.environ.get("BIG_SCRATCH") or os.environ.get("TMPDIR") or tempfile.gettempdir())
        work = base_dir / f"frob-n00-30-synth-{os.getpid()}"
        work.mkdir(parents=True, exist_ok=True)

        mat_sha = "a" * 64
        clean_toml = f'''schema = "frob.external_review/1"
bead = "N00-30"
reviewed_commit = "154015c7b03d99144d931d799076da5d6c19087e"
review_date = "2026-12-23"
round_c_seed = 30
stop_rule_max_critical = 0
stop_rule_max_major = 3
same_family_limits_status = "standing-with-round-d-readjudication"
owner_proceed_decision = ""

[negative_control]
executed_before_round = "B"
reviewer_role = "External reviewer (Gemini Neon)"
independence_statement = "Text was authored by Claude; this reviewer authored none of it."
planted_count = 3
caught_count = 3
required_min_caught = 2
passed = true

[[negative_control.plant]]
id = "P1"
kind = "wrong-constant"
source_path = "a"
detected_finding_id = "F1"
caught = true
summary = "caught"

[[negative_control.plant]]
id = "P2"
kind = "undefined-symbol"
source_path = "b"
detected_finding_id = "F2"
caught = true
summary = "caught"

[[negative_control.plant]]
id = "P3"
kind = "contradicted-dependency"
source_path = "c"
detected_finding_id = "F3"
caught = true
summary = "caught"

[[round]]
code = "A"
review_log_round = 25
date = "2026-12-23"
title = "Round A"
reviewer_role = "External reviewer"
independence_statement = "Text was authored by Claude; reviewer did not write it."
charter = ["Q1"]
counts = {{ critical = 0, major = 1, minor = 0 }}
stop_rule_met = true

[[round.material]]
key = "EPIC-PROGRAM"
path = "planning/fable/beads/defs/U00/EPIC-PROGRAM.md"
sha256 = "{mat_sha}"
milestone = "M0"
unit = "U00"

[[round.finding]]
id = "S-01"
severity = "major"
location = "EPIC-PROGRAM"
bead = "EPIC-PROGRAM"
bead_status_at_review = "open"
statement = "s"
evidence = "e"
replacement = "r"
disposition = "applied"
disposition_ref = "commit:abc1234"
status = "closed"

[[round]]
code = "B"
review_log_round = 26
date = "2026-12-23"
title = "Round B"
reviewer_role = "External reviewer"
independence_statement = "Text was authored by Claude; reviewer did not write it."
charter = ["Q1"]
counts = {{ critical = 0, major = 0, minor = 0 }}
stop_rule_met = true

[[round.material]]
key = "N00-KA"
path = "planning/fable/beads/defs/U00/N00-KA.md"
sha256 = "{mat_sha}"
milestone = "M0"
unit = "U00"

[[round]]
code = "C"
review_log_round = 27
date = "2026-12-23"
title = "Round C"
reviewer_role = "External reviewer"
independence_statement = "Text was authored by Claude; reviewer did not write it."
charter = ["Q1"]
counts = {{ critical = 0, major = 0, minor = 0 }}
stop_rule_met = true

[[round.material]]
key = "N00-10"
path = "planning/fable/beads/defs/U00/N00-10.md"
sha256 = "{mat_sha}"
milestone = "M0"
unit = "U00"
'''
        clean_path = work / "clean.toml"
        clean_path.write_text(clean_toml, encoding="utf-8")
        rep_clean = validate_external_review(
            REPO_ROOT, external_review_toml=clean_path, check_digests=False, check_review_log=False
        )
        self.assertTrue(rep_clean["ok"], rep_clean["errors"])
        self.assertTrue(rep_clean["review_complete"])

        # Open critical finding blocks review_complete()
        crit_path = work / "open_crit.toml"
        crit_toml = (
            clean_toml
            .replace("counts = { critical = 0, major = 1, minor = 0 }", "counts = { critical = 1, major = 0, minor = 0 }", 1)
            .replace("stop_rule_met = true", "stop_rule_met = false", 1)
            .replace('severity = "major"', 'severity = "critical"', 1)
            .replace('status = "closed"', 'status = "open"', 1)
        )
        crit_path.write_text(crit_toml, encoding="utf-8")
        rep_crit = validate_external_review(
            REPO_ROOT, external_review_toml=crit_path, check_digests=False, check_review_log=False
        )
        self.assertTrue(rep_crit["ok"], rep_crit["errors"])
        self.assertEqual(rep_crit["critical_findings_open"], 1)
        self.assertFalse(rep_crit["review_complete"])

        # Applied without disposition_ref fails validation
        noref_path = work / "applied_noref.toml"
        noref_path.write_text(clean_toml.replace('disposition_ref = "commit:abc1234"', 'disposition_ref = ""', 1), encoding="utf-8")
        rep_noref = validate_external_review(
            REPO_ROOT, external_review_toml=noref_path, check_digests=False, check_review_log=False
        )
        self.assertFalse(rep_noref["ok"])

        # Missing disposition fails validation
        nodisp_path = work / "nodisp.toml"
        nodisp_path.write_text(clean_toml.replace('disposition = "applied"', 'disposition = ""', 1), encoding="utf-8")
        rep_nodisp = validate_external_review(
            REPO_ROOT, external_review_toml=nodisp_path, check_digests=False, check_review_log=False
        )
        self.assertFalse(rep_nodisp["ok"])

        # Missing independence statement fails validation
        noind_path = work / "noind.toml"
        noind_path.write_text(
            clean_toml.replace('independence_statement = "Text was authored by Claude; reviewer did not write it."', 'independence_statement = "reviewed"', 1),
            encoding="utf-8",
        )
        rep_noind = validate_external_review(
            REPO_ROOT, external_review_toml=noind_path, check_digests=False, check_review_log=False
        )
        self.assertFalse(rep_noind["ok"])

        # Forged stop_rule_met=true on a round with >3 majors fails validation and blocks completion
        forged_path = work / "forged_stop.toml"
        extra_majors = "\n".join(
            f'''[[round.finding]]
id = "M-0{k}"
severity = "major"
location = "EPIC-PROGRAM"
bead = "EPIC-PROGRAM"
bead_status_at_review = "open"
statement = "s"
evidence = "e"
replacement = "r"
disposition = "deferred"
disposition_ref = "EPIC-PROGRAM (M0)"
status = "open"
'''
            for k in (2, 3, 4)
        )
        forged_toml = clean_toml.replace(
            "counts = { critical = 0, major = 1, minor = 0 }",
            "counts = { critical = 0, major = 4, minor = 0 }",
            1,
        ).replace(
            'status = "closed"\n\n[[round]]',
            f'status = "closed"\n\n{extra_majors}\n[[round]]',
            1,
        )
        forged_path.write_text(forged_toml, encoding="utf-8")
        rep_forged = validate_external_review(
            REPO_ROOT, external_review_toml=forged_path, check_digests=False, check_review_log=False
        )
        self.assertFalse(rep_forged["ok"])
        self.assertFalse(rep_forged["review_complete"])

        # Closing every finding afterwards does not change stop_rule_met on a round that exceeded the bar.
        all_closed_path = work / "all_closed.toml"
        all_closed_toml = (
            forged_toml.replace("stop_rule_met = true", "stop_rule_met = false", 1)
            .replace('status = "open"', 'status = "closed"')
        )
        all_closed_path.write_text(all_closed_toml, encoding="utf-8")
        rep_all_closed = validate_external_review(
            REPO_ROOT, external_review_toml=all_closed_path, check_digests=False, check_review_log=False
        )
        self.assertTrue(rep_all_closed["ok"], rep_all_closed["errors"])
        self.assertFalse(rep_all_closed["review_complete"])

        # Appending a clean repeat Round A (higher review_log_round) must read changed text
        # (step 7 of N00-30), then stands in for an initial failing Round A while an open
        # critical in the initial run still blocks review_complete.
        repeat_round_a_same = f'''
[[round]]
code = "A"
review_log_round = 29
date = "2026-12-23"
title = "Round A (repeat)"
reviewer_role = "External reviewer"
independence_statement = "Text was authored by Claude; reviewer did not write it."
charter = ["Q1"]
counts = {{ critical = 0, major = 0, minor = 0 }}
stop_rule_met = true

[[round.material]]
key = "EPIC-PROGRAM"
path = "planning/fable/beads/defs/U00/EPIC-PROGRAM.md"
sha256 = "{mat_sha}"
milestone = "M0"
unit = "U00"
'''
        changed_sha = "b" * 64
        repeat_round_a = repeat_round_a_same.replace(mat_sha, changed_sha)
        failing_initial = (
            clean_toml
            .replace("counts = { critical = 0, major = 1, minor = 0 }", "counts = { critical = 1, major = 0, minor = 0 }", 1)
            .replace("stop_rule_met = true", "stop_rule_met = false", 1)
            .replace('severity = "major"', 'severity = "critical"', 1)
        )
        # Re-reading the exact same unchanged material digests is refused.
        repeat_same_path = work / "repeat_same_material.toml"
        repeat_same_path.write_text(failing_initial + repeat_round_a_same, encoding="utf-8")
        rep_repeat_same = validate_external_review(
            REPO_ROOT, external_review_toml=repeat_same_path, check_digests=False, check_review_log=False
        )
        self.assertFalse(rep_repeat_same["ok"])
        self.assertFalse(rep_repeat_same["review_complete"])
        self.assertTrue(
            any("read no material that changed since its previous run" in e for e in rep_repeat_same["errors"]),
            rep_repeat_same["errors"],
        )

        repeat_ok_path = work / "repeat_ok.toml"
        repeat_ok_path.write_text(failing_initial + repeat_round_a, encoding="utf-8")
        rep_repeat = validate_external_review(
            REPO_ROOT, external_review_toml=repeat_ok_path, check_digests=False, check_review_log=False
        )
        self.assertTrue(rep_repeat["ok"], rep_repeat["errors"])
        self.assertTrue(rep_repeat["review_complete"])

        repeat_open_crit_path = work / "repeat_open_crit.toml"
        repeat_open_crit_path.write_text(
            failing_initial.replace('status = "closed"', 'status = "open"', 1) + repeat_round_a,
            encoding="utf-8",
        )
        rep_repeat_open = validate_external_review(
            REPO_ROOT, external_review_toml=repeat_open_crit_path, check_digests=False, check_review_log=False
        )
        self.assertTrue(rep_repeat_open["ok"], rep_repeat_open["errors"])
        self.assertFalse(rep_repeat_open["review_complete"])

        repeat_bad_order_path = work / "repeat_bad_order.toml"
        repeat_bad_order_path.write_text(
            failing_initial + repeat_round_a.replace("review_log_round = 29", "review_log_round = 24"),
            encoding="utf-8",
        )
        rep_repeat_bad = validate_external_review(
            REPO_ROOT, external_review_toml=repeat_bad_order_path, check_digests=False, check_review_log=False
        )
        self.assertFalse(rep_repeat_bad["ok"])

    def test_all_three_planted_process_controls_caught(self) -> None:
        base_dir = Path(os.environ.get("BIG_SCRATCH") or os.environ.get("TMPDIR") or tempfile.gettempdir())
        for plant in ("wrong-constant", "undefined-symbol", "contradicted-dependency"):
            pdir = base_dir / f"frob-n00-30-plant-{plant}-{os.getpid()}"
            pdefs = _stage_planted_defs(plant, pdir)
            hits = check_planted_process_controls(pdefs)
            self.assertTrue(any(h["plant"] == plant for h in hits), f"plant {plant} not caught: {hits}")

    def test_fail_closed_forged_commit_missing_log_weak_nc_and_missing_defs(self) -> None:
        from tools.oracle.review_rounds.validate import _batch_read_files_at_commit

        # Forged commit in a git checkout must never fall back to reading working-tree files.
        forged_blobs = _batch_read_files_at_commit(REPO_ROOT, "0" * 40, ["AGENTS.md"])
        self.assertEqual(forged_blobs, {"AGENTS.md": None})

        # Missing defs_root must fail closed rather than silently returning 0 hits.
        with tempfile.TemporaryDirectory() as tmp:
            empty_defs = Path(tmp) / "no_defs"
            empty_defs.mkdir()
            rep_defs = run_all(empty_defs)
            self.assertFalse(rep_defs["ok"])
            self.assertEqual(len(rep_defs["planted_process_hits"]), 3)

            # Missing review_log.toml when check_review_log=True must fail closed.
            rep_missing_rl = validate_external_review(
                REPO_ROOT,
                review_log_toml=Path(tmp) / "nonexistent_review_log.toml",
                check_digests=False,
                check_review_log=True,
            )
            self.assertFalse(rep_missing_rl["ok"])
            self.assertTrue(
                any("review_log.toml missing" in e for e in rep_missing_rl["errors"]),
                rep_missing_rl["errors"],
            )

            # Lowering required_min_caught below 2 or passing bool-as-int must fail closed.
            ext_src = (REPO_ROOT / "docs/provenance/external_review.toml").read_text(encoding="utf-8")
            weak_nc = (
                ext_src
                .replace("caught_count = 3", "caught_count = 0", 1)
                .replace("required_min_caught = 2", "required_min_caught = 0", 1)
                .replace("caught = true", "caught = false")
            )
            weak_path = Path(tmp) / "weak_nc.toml"
            weak_path.write_text(weak_nc, encoding="utf-8")
            rep_weak = validate_external_review(
                REPO_ROOT, external_review_toml=weak_path, check_digests=False, check_review_log=False
            )
            self.assertFalse(rep_weak["ok"])
            self.assertFalse(rep_weak["negative_control_passed"])

            bool_int = ext_src.replace("stop_rule_max_critical = 0", "stop_rule_max_critical = true", 1)
            bool_path = Path(tmp) / "bool_int.toml"
            bool_path.write_text(bool_int, encoding="utf-8")
            rep_bool = validate_external_review(
                REPO_ROOT, external_review_toml=bool_path, check_digests=False, check_review_log=False
            )
            self.assertFalse(rep_bool["ok"])

            # Direct CLI execution must work without ImportError.
            import subprocess
            import sys

            cli = subprocess.run(
                [sys.executable, str(REPO_ROOT / "tools/oracle/review_rounds/validate.py"), "--help"],
                capture_output=True,
                text=True,
                timeout=15,
                check=False,
            )
            self.assertEqual(cli.returncode, 0, cli.stderr)

            # Negative control mismatch (caught_count=3 but plants all caught=false) must NOT set negative_control_passed=True.
            forged_nc = ext_src.replace("caught = true", "caught = false")
            forged_nc_path = Path(tmp) / "forged_nc.toml"
            forged_nc_path.write_text(forged_nc, encoding="utf-8")
            rep_forged_nc = validate_external_review(
                REPO_ROOT, external_review_toml=forged_nc_path, check_digests=False, check_review_log=False
            )
            self.assertFalse(rep_forged_nc["ok"])
            self.assertFalse(rep_forged_nc["negative_control_passed"])

            # Bool-as-int in round.counts must be refused.
            bool_counts = ext_src.replace("critical = 0", "critical = false", 1)
            if bool_counts == ext_src:
                bool_counts = ext_src.replace("minor = 0", "minor = false", 1)
            bool_counts_path = Path(tmp) / "bool_counts.toml"
            bool_counts_path.write_text(bool_counts, encoding="utf-8")
            rep_bool_counts = validate_external_review(
                REPO_ROOT, external_review_toml=bool_counts_path, check_digests=False, check_review_log=False
            )
            self.assertFalse(rep_bool_counts["ok"])

            # Digit-bounded tally check rejects "1X critical" matching "X critical".
            rl_src = (REPO_ROOT / "docs/provenance/review_log.toml").read_text(encoding="utf-8")
            bad_rl = Path(tmp) / "bad_review_log.toml"
            import re as _re
            bad_rl.write_text(_re.sub(r"(\d+) critical, (\d+) major, (\d+) minor", r"1\1 critical, \2 major, \3 minor", rl_src), encoding="utf-8")
            rep_bad_rl = validate_external_review(
                REPO_ROOT, review_log_toml=bad_rl, check_digests=False, check_review_log=True
            )
            self.assertFalse(rep_bad_rl["ok"])
            self.assertTrue(any("missing exact tally" in e for e in rep_bad_rl["errors"]), rep_bad_rl["errors"])

            # Valid repeated Round A with changed material digest against reviewed_commit must pass with check_digests=True.
            import hashlib
            from tools.oracle.review_rounds.validate import _batch_read_files_at_commit
            import tomllib as _tomllib

            ext_doc = _tomllib.loads(ext_src)
            rcommit = ext_doc["reviewed_commit"]
            blob = _batch_read_files_at_commit(REPO_ROOT, rcommit, ["planning/fable/beads/defs/U00/EPIC-PROGRAM.md"])[
                "planning/fable/beads/defs/U00/EPIC-PROGRAM.md"
            ]
            self.assertIsNotNone(blob)
            real_sha = hashlib.sha256(blob).hexdigest()
            prior_sha = "0" * 64 if real_sha != "0" * 64 else "1" * 64
            prior_round = ext_src.replace(f'sha256 = "{real_sha}"', f'sha256 = "{prior_sha}"', 1)
            repeat_block = f'''
[[round]]
code = "A"
review_log_round = 99
date = "2026-12-23"
title = "Round A (repeat)"
reviewer_role = "External reviewer"
independence_statement = "Text was authored by Claude; reviewer did not write it."
charter = ["Q1"]
counts = {{ critical = 0, major = 0, minor = 0 }}
stop_rule_met = true

[[round.material]]
key = "EPIC-PROGRAM"
path = "planning/fable/beads/defs/U00/EPIC-PROGRAM.md"
sha256 = "{real_sha}"
milestone = "M0"
unit = "U00"
'''
            rep_path = Path(tmp) / "repeat_check_digests.toml"
            rep_path.write_text(prior_round + repeat_block, encoding="utf-8")
            rep_repeat_digests = validate_external_review(
                REPO_ROOT, external_review_toml=rep_path, check_digests=True, check_review_log=False
            )
            self.assertTrue(rep_repeat_digests["ok"], rep_repeat_digests["errors"])


if __name__ == "__main__":
    unittest.main()
