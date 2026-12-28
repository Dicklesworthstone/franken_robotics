#!/usr/bin/env python3
"""Unit and negative-control tests for N00-31 claim audit arithmetic and schema.

Implements every test named in N00-31's test plan:
  - c053_scene_bytes
  - c055_resolution_and_force
  - c089_overall_gain
  - c054_warehouse_bytes
  - c060_kappa_times_u
  - c045_world_steps
  - c040_quadruped_cap
  - c061_reads_conditioning_result
  - counts_sum_to_18
plus negative-control tests for:
  - missing reopened source and arithmetic (rejected by schema check)
  - modification of the first-round file (rejected by SHA-256 immutability check)
  - planted wrong recomputation (C053 computed with 1 byte/sample -> 37.5 MB)
  - missing affected_beads/change_ref on non-confirmed/non-material outcomes.
"""

from __future__ import annotations

import json
import shutil
import sys
import tempfile
import unittest
from pathlib import Path

REPO_ROOT = Path(__file__).resolve().parents[3]
if str(REPO_ROOT) not in sys.path:
    sys.path.insert(0, str(REPO_ROOT))

from tools.oracle.audit_claims.arithmetic import (
    EXPECTED_ROUND2_IDS,
    ROUND1_COMMITTED_SHA256,
    ROUND2_CLAIM_COUNT,
    compute_c040_quadruped_cap,
    compute_c045_world_steps,
    compute_c050_sampling_cost,
    compute_c053_scene_bytes,
    compute_c054_scene_table,
    compute_c055_resolution_and_force,
    compute_c060_kappa_times_u,
    compute_c087_step_cost_us,
    compute_c089_overall_gain,
)
from tools.oracle.audit_claims.validate import (
    load_jsonl,
    resolve_c061_conditioning,
    validate_all,
)


def _write_jsonl(path: Path, rows: list[dict]) -> None:
    path.write_text(
        "\n".join(json.dumps(r, ensure_ascii=False) for r in rows) + "\n",
        encoding="utf-8",
    )


class ClaimAuditArithmeticTests(unittest.TestCase):
    """Exact arithmetic, C061 conditioning linkage, and schema/negative-control checks."""

    def test_c053_scene_bytes(self) -> None:
        """c053_scene_bytes: 2 * 300 / 0.02^3 = 75 MB; * 8,192 = 614.4 GB (614 GB)."""
        res = compute_c053_scene_bytes()
        self.assertEqual(res["samples"]["exact"], "37500000")
        self.assertEqual(res["scene_bytes"]["exact"], "75000000")
        self.assertEqual(res["scene_mb"]["exact"], "75")
        self.assertEqual(res["total_bytes"]["exact"], "614400000000")
        self.assertAlmostEqual(res["total_gb"]["float"], 614.4, places=9)
        self.assertEqual(res["total_gb_rounded_int"], 614)

        # Planted wrong recomputation: 1 byte per sample halves the home to 37.5 MB.
        planted = compute_c053_scene_bytes(bytes_per_sample=1)
        self.assertAlmostEqual(planted["scene_mb"]["float"], 37.5, places=9)
        self.assertNotAlmostEqual(planted["scene_mb"]["float"], 75.0, places=3)

    def test_c055_resolution_and_force(self) -> None:
        """c055_resolution_and_force: 20 m / 65,536 = 0.305 mm; * 10^5 N/m = 30.5 N."""
        res = compute_c055_resolution_and_force()
        self.assertEqual(res["levels"], 65536)
        self.assertEqual(res["quantum_m"]["exact"], "5/16384")
        self.assertAlmostEqual(res["quantum_mm"]["float"], 0.30517578125, places=9)
        self.assertEqual(res["quantum_mm_3dp"], 0.305)
        self.assertAlmostEqual(res["force_quantum_n"]["float"], 30.517578125, places=9)
        self.assertEqual(res["force_quantum_n_1dp"], 30.5)
        # Blended plan §19.4 truncation to +-8 cm -> ~2.44 um step, ~0.122 N half-step ripple.
        self.assertAlmostEqual(res["truncated_step_um"]["float"], 2.4414435, places=4)
        self.assertAlmostEqual(res["truncated_half_step_force_n"]["float"], 0.122072, places=4)

    def test_c089_overall_gain(self) -> None:
        """c089_overall_gain: 1 / (0.8 + 0.2 / 1.5) = 15/14 = 1.071 (< 1.1)."""
        res = compute_c089_overall_gain()
        self.assertEqual(res["overall_gain"]["exact"], "15/14")
        self.assertEqual(res["overall_gain_3dp"], 1.071)
        self.assertTrue(res["strictly_below_1p1"])
        self.assertEqual(res["ceiling_infinite_arith_speedup"]["exact"], "5/4")

    def test_c054_warehouse_bytes(self) -> None:
        """c054_warehouse_bytes: warehouse 60x40x8 at 2 cm = 4.8 GB; at 1 cm = 38.4 GB."""
        res = compute_c054_scene_table()
        wh = res["scenes"]["warehouse"]
        home = res["scenes"]["home"]
        bldg = res["scenes"]["building"]

        self.assertAlmostEqual(home["2cm"]["dense_mb"]["float"], 75.0, places=9)
        self.assertAlmostEqual(wh["4cm"]["dense_gb"]["float"], 0.6, places=9)
        self.assertAlmostEqual(wh["2cm"]["dense_gb"]["float"], 4.8, places=9)
        self.assertAlmostEqual(wh["1cm"]["dense_gb"]["float"], 38.4, places=9)
        self.assertAlmostEqual(bldg["2cm"]["dense_gb"]["float"], 14.4, places=9)
        self.assertAlmostEqual(bldg["1cm"]["dense_gb"]["float"], 115.2, places=9)

        self.assertEqual(res["capacities_4090_dense"]["home_2cm"], [160, 213])
        self.assertEqual(res["capacities_4090_dense"]["warehouse_2cm"], [2, 3])
        self.assertEqual(res["capacities_4090_dense"]["warehouse_1cm"], [0, 0])
        # Narrow-band 1 cm warehouse is 5.6-14.0 GB (6.3-15.75 GB with +12.5% labels), fitting 16 GB 4090.
        self.assertAlmostEqual(wh["1cm"]["band_lo_gb"]["float"], 5.6, places=6)
        self.assertAlmostEqual(wh["1cm"]["band_hi_gb"]["float"], 14.0, places=6)
        self.assertTrue(res["warehouse_1cm_narrow_band_fits_16gb_4090"])
        self.assertTrue(res["warehouse_1cm_narrow_band_with_labels_fits_16gb_4090"])

    def test_c060_kappa_times_u(self) -> None:
        """c060_kappa_times_u: raw 0.12-0.18 (0.119-0.179 at 2^-24), scaled 0.012-0.030."""
        res = compute_c060_kappa_times_u()
        self.assertEqual(res["u_single_exact"]["exact"], f"1/{1 << 24}")
        self.assertAlmostEqual(res["near_rigid_raw"]["exact_lo"]["float"], 2e6 * 2**-24, places=9)
        self.assertAlmostEqual(res["near_rigid_raw"]["exact_hi"]["float"], 3e6 * 2**-24, places=9)
        self.assertAlmostEqual(res["near_rigid_raw"]["rounded_u_lo"]["float"], 0.12, places=9)
        self.assertAlmostEqual(res["near_rigid_raw"]["rounded_u_hi"]["float"], 0.18, places=9)
        self.assertAlmostEqual(res["near_rigid_scaled"]["rounded_u_lo"]["float"], 0.012, places=9)
        self.assertAlmostEqual(res["near_rigid_scaled"]["rounded_u_hi"]["float"], 0.030, places=9)
        # Discrepancy with C060's printed 0.14-0.19 raw is recorded, never silently adopted.
        self.assertFalse(res["raw_matches_printed_0p14_0p19"])

    def test_c045_world_steps(self) -> None:
        """c045_world_steps: 4,096 * (10 s / 2 ms) = 2.048e7 world-steps (2.048e6 control steps)."""
        res = compute_c045_world_steps()
        self.assertEqual(res["world_steps"]["exact"], "20480000")
        self.assertEqual(res["control_steps"]["exact"], "2048000")
        self.assertAlmostEqual(res["gpu_quad_wall_s"]["float"], 10.24, places=9)
        self.assertAlmostEqual(res["gpu_hum_wall_s"]["float"], 40.96, places=9)
        self.assertAlmostEqual(res["referee_24core_0p2x_wall_s"]["float"], 40960 / 4.8, places=6)

    def test_c040_quadruped_cap(self) -> None:
        """c040_quadruped_cap: 354 / 54 = 59/9 = 6.56 (< 10x solo ceiling)."""
        res = compute_c040_quadruped_cap()
        self.assertEqual(res["quadruped_cap"]["exact"], "59/9")
        self.assertEqual(res["quadruped_cap_2dp"], 6.56)
        self.assertEqual(res["quadruped_cap_1dp"], 6.6)
        self.assertFalse(res["reaches_10x_alone"])
        self.assertAlmostEqual(res["uncorrected_training_only_cap"]["float"], 474 / 174, places=9)

    def test_c050_and_c087_supporting_arithmetic(self) -> None:
        """Supporting arithmetic for C050 (sampling cost) and C087 (per-world step cost)."""
        c50 = compute_c050_sampling_cost()
        self.assertEqual(c50["lowest_published_steps_per_tick"], 40500)
        self.assertEqual(c50["lowest_published_steps_per_episode_20s"], 40_500_000)
        self.assertEqual(c50["lowest_published_ratio_vs_policy"]["exact"], "4050")
        c87 = compute_c087_step_cost_us()
        self.assertEqual(c87["quad_target_us"]["exact"], "1/2")
        self.assertEqual(c87["hum_target_us"]["exact"], "2")

    def test_c061_reads_conditioning_result(self) -> None:
        """c061_reads_conditioning_result: live hypothesis-grade naming N38a-11 + receipt-on-file linkage."""
        pilots_path = REPO_ROOT / "crates/frob-conformance/registry/pilots.toml"
        receipts_dir = REPO_ROOT / "receipts/pilots"
        live = resolve_c061_conditioning(pilots_path, receipts_dir)
        r2_rows = {
            r["claim_id"]: r
            for r in load_jsonl(REPO_ROOT / "planning/fable/mor/MOR_CLAIMS_AUDIT_ROUND_2.jsonl")
        }
        c061 = r2_rows["C061"]

        if live["result_on_file"]:
            self.assertEqual(c061["conditioning_receipt_hash"], live["receipt_hash"])
            self.assertIs(c061["within_factor_10"], live["within_factor_10"])
            self.assertEqual(c061["outcome"], live["expected_outcome"])
        else:
            self.assertEqual(c061["outcome"], "hypothesis-grade")
            self.assertEqual(c061["experiment_bead"], "N38a-11")
            self.assertIsNone(c061["conditioning_receipt_hash"])
            self.assertIsNone(c061["within_factor_10"])

        # Exercise both on-file branches (within_factor_10=True -> confirmed; False -> rejected).
        with tempfile.TemporaryDirectory() as tmp:
            tmp_dir = Path(tmp)
            for within_flag, expected_outcome in [(True, "confirmed"), (False, "rejected")]:
                sub = tmp_dir / f"case_{within_flag}"
                rcpt_dir = sub / "receipts"
                rcpt_dir.mkdir(parents=True)
                digest_hex = "a" * 64 if within_flag else "b" * 64
                receipt_hash = f"blake3:{digest_hex}"
                (rcpt_dir / f"{digest_hex}.json").write_text(
                    json.dumps(
                        {
                            "surveys": [
                                {
                                    "robot": "g1-reduced-30",
                                    "impedance": "near-rigid",
                                    "raw": {"row20_comparison": {"within_factor_10": within_flag}},
                                    "scaled": {"row20_comparison": {"within_factor_10": within_flag}},
                                }
                            ]
                        }
                    ),
                    encoding="utf-8",
                )
                synth_pilots = sub / "pilots.toml"
                synth_pilots.write_text(
                    '[[pilot]]\nid = "PILOT-PT-20"\nrerun_owner = "N38a-11"\n'
                    f'[[pilot.result]]\nreceipt = "{receipt_hash}"\n',
                    encoding="utf-8",
                )
                resolved = resolve_c061_conditioning(synth_pilots, rcpt_dir)
                self.assertTrue(resolved["result_on_file"])
                self.assertEqual(resolved["receipt_hash"], receipt_hash)
                self.assertIs(resolved["within_factor_10"], within_flag)
                self.assertEqual(resolved["expected_outcome"], expected_outcome)

    def test_counts_sum_to_18(self) -> None:
        """counts_sum_to_18: full validation passes, 0 NOT_AUDITED remain, review_log matches."""
        report = validate_all(REPO_ROOT)
        self.assertTrue(report["ok"], f"validation failed: {report['errors']}")
        self.assertEqual(report["round1_sha256"], ROUND1_COMMITTED_SHA256)
        self.assertTrue(report["round1_sha256_matches"])
        self.assertEqual(report["round2_count"], ROUND2_CLAIM_COUNT)
        self.assertEqual(report["counts_sum"], ROUND2_CLAIM_COUNT)
        self.assertEqual(report["remaining_not_audited"], 0)
        self.assertEqual(sum(report["counts"].values()), 18)
        self.assertIsNotNone(report["review_log_round"])
        self.assertGreaterEqual(report["review_log_round"], 17)
        claim_ids = tuple(c["claim_id"] for c in report["claims"])
        self.assertEqual(claim_ids, EXPECTED_ROUND2_IDS)

    def test_negative_control_missing_evidence_rejected(self) -> None:
        """Negative control: an audit record with an outcome and no reopened source or arithmetic fails."""
        with tempfile.TemporaryDirectory() as tmp:
            r2_copy = Path(tmp) / "round2.jsonl"
            rows = load_jsonl(REPO_ROOT / "planning/fable/mor/MOR_CLAIMS_AUDIT_ROUND_2.jsonl")
            for row in rows:
                if row["claim_id"] == "C088":
                    row["audit_sources_reopened"] = []
                    row["audit_arithmetic"] = None
            _write_jsonl(r2_copy, rows)
            report = validate_all(REPO_ROOT, round2_path=r2_copy)
            self.assertFalse(report["ok"])
            self.assertTrue(
                any("C088" in e and "no reopened source or arithmetic" in e for e in report["errors"]),
                f"expected C088 evidence refusal, got {report['errors']}",
            )

    def test_negative_control_round1_edit_rejected(self) -> None:
        """Negative control: editing the first-round file is caught by committed SHA-256."""
        with tempfile.TemporaryDirectory() as tmp:
            r1_copy = Path(tmp) / "round1.jsonl"
            shutil.copy2(REPO_ROOT / "planning/fable/mor/MOR_CLAIMS_AUDITED.jsonl", r1_copy)
            r1_copy.write_text(r1_copy.read_text(encoding="utf-8") + " ", encoding="utf-8")
            report = validate_all(REPO_ROOT, round1_path=r1_copy)
            self.assertFalse(report["ok"])
            self.assertFalse(report["round1_sha256_matches"])
            self.assertTrue(
                any("round-1 file modified" in e for e in report["errors"]),
                f"expected round-1 digest mismatch, got {report['errors']}",
            )

    def test_negative_control_planted_c053_one_byte_per_sample_rejected(self) -> None:
        """Negative control: C053 recomputed with 1 byte/sample (37.5 MB) is caught."""
        with tempfile.TemporaryDirectory() as tmp:
            r2_copy = Path(tmp) / "round2.jsonl"
            rows = load_jsonl(REPO_ROOT / "planning/fable/mor/MOR_CLAIMS_AUDIT_ROUND_2.jsonl")
            for row in rows:
                if row["claim_id"] == "C053":
                    row["audit_computed_values"]["bytes_per_sample"] = 1
                    row["audit_computed_values"]["scene_mb"] = 37.5
                    row["audit_computed_values"]["total_gb"] = 307.2
            _write_jsonl(r2_copy, rows)
            report = validate_all(REPO_ROOT, round2_path=r2_copy)
            self.assertFalse(report["ok"])
            self.assertTrue(
                any("C053" in e and "scene_mb" in e for e in report["errors"]),
                f"expected C053 37.5 MB mismatch, got {report['errors']}",
            )

    def test_negative_control_missing_affected_beads_rejected(self) -> None:
        """Negative control: partially-supported / rejected / hypothesis-grade without affected_beads fails."""
        with tempfile.TemporaryDirectory() as tmp:
            r2_copy = Path(tmp) / "round2.jsonl"
            rows = load_jsonl(REPO_ROOT / "planning/fable/mor/MOR_CLAIMS_AUDIT_ROUND_2.jsonl")
            for row in rows:
                if row["claim_id"] == "C035":
                    row["affected_beads"] = []
            _write_jsonl(r2_copy, rows)
            report = validate_all(REPO_ROOT, round2_path=r2_copy)
            self.assertFalse(report["ok"])
            self.assertTrue(
                any("C035" in e and "affected_beads" in e for e in report["errors"]),
                f"expected C035 affected_beads failure, got {report['errors']}",
            )

    def test_review_log_zero_partially_supported_preserved(self) -> None:
        """Zero count for partially-supported must not fall through `or` to None."""
        from tools.oracle.audit_claims.validate import validate_review_log_round

        with tempfile.TemporaryDirectory() as tmp:
            rl = Path(tmp) / "review_log.toml"
            rl.write_text(
                '[[round]]\n'
                'n = 42\n'
                'by = "N00-31"\n'
                'examined = "N00-31 claims"\n'
                'findings = "12 confirmed, 0 partially-supported, 4 hypothesis-grade, 1 rejected, 1 non-material"\n',
                encoding="utf-8",
            )
            expected = {
                "confirmed": 12,
                "partially-supported": 0,
                "hypothesis-grade": 4,
                "rejected": 1,
                "non-material": 1,
            }
            round_n, errs = validate_review_log_round(rl, expected)
            self.assertEqual(round_n, 42)
            self.assertEqual(errs, [])

    def test_review_log_prefers_by_attribution_word_boundary_int_n_and_non_dict_survey(self) -> None:
        from tools.oracle.audit_claims.validate import (
            _extract_within_factor_10,
            validate_review_log_round,
        )

        # 1. Later round that only mentions N00-31 in `examined` must not hijack the `by = "... N00-31 ..."` round.
        with tempfile.TemporaryDirectory() as tmp:
            expected = {
                "confirmed": 10,
                "partially-supported": 3,
                "hypothesis-grade": 3,
                "rejected": 1,
                "non-material": 1,
            }
            rl = Path(tmp) / "review_log.toml"
            rl.write_text(
                '[[round]]\n'
                'n = 17\n'
                'by = "independent audit (N00-31)"\n'
                'examined = "18 MOR claims"\n'
                'findings = "10 confirmed, 3 partially-supported, 3 hypothesis-grade, 1 rejected, 1 non-material"\n'
                '[[round]]\n'
                'n = 99\n'
                'by = "later meta-review"\n'
                'examined = "cross-check of N00-31 and N00-32"\n'
                'findings = "0 critical, 0 major, 0 minor"\n',
                encoding="utf-8",
            )
            round_n, errs = validate_review_log_round(rl, expected)
            self.assertEqual(round_n, 17)
            self.assertEqual(errs, [])

            # 2. Trailing word boundary prevents "10 confirmedly" from matching "confirmed".
            rl_word = Path(tmp) / "review_log_word.toml"
            rl_word.write_text(
                '[[round]]\n'
                'n = 17\n'
                'by = "N00-31"\n'
                'findings = "10 confirmedly, 3 partially-supported, 3 hypothesis-grade, 1 rejected, 1 non-material"\n',
                encoding="utf-8",
            )
            _, errs_word = validate_review_log_round(rl_word, expected)
            self.assertTrue(any("confirmed" in e for e in errs_word), errs_word)

            # 3. Non-integer `n` (boolean or string) fails cleanly without ValueError/KeyError.
            rl_bad_n = Path(tmp) / "review_log_bad_n.toml"
            rl_bad_n.write_text(
                '[[round]]\n'
                'n = true\n'
                'by = "N00-31"\n'
                'findings = "10 confirmed, 3 partially-supported, 3 hypothesis-grade, 1 rejected, 1 non-material"\n',
                encoding="utf-8",
            )
            bad_n, errs_bad_n = validate_review_log_round(rl_bad_n, expected)
            self.assertIsNone(bad_n)
            self.assertTrue(any("non-integer" in e for e in errs_bad_n), errs_bad_n)

        # 4. Non-dict `survey["raw"]` must not crash `_extract_within_factor_10`.
        self.assertIsNone(
            _extract_within_factor_10({"surveys": [{"raw": "not-a-dict", "scaled": []}]})
        )
        self.assertIs(
            _extract_within_factor_10(
                {
                    "surveys": [
                        {"raw": "not-a-dict", "scaled": {"row20_comparison": {"within_factor_10": True}}}
                    ]
                }
            ),
            True,
        )


# Direct aliases matching the exact unit test names cited in N00-31's test plan.
c053_scene_bytes = ClaimAuditArithmeticTests.test_c053_scene_bytes
c055_resolution_and_force = ClaimAuditArithmeticTests.test_c055_resolution_and_force
c089_overall_gain = ClaimAuditArithmeticTests.test_c089_overall_gain
c054_warehouse_bytes = ClaimAuditArithmeticTests.test_c054_warehouse_bytes
c060_kappa_times_u = ClaimAuditArithmeticTests.test_c060_kappa_times_u
c045_world_steps = ClaimAuditArithmeticTests.test_c045_world_steps
c040_quadruped_cap = ClaimAuditArithmeticTests.test_c040_quadruped_cap
c061_reads_conditioning_result = ClaimAuditArithmeticTests.test_c061_reads_conditioning_result
counts_sum_to_18 = ClaimAuditArithmeticTests.test_counts_sum_to_18


if __name__ == "__main__":
    unittest.main()
