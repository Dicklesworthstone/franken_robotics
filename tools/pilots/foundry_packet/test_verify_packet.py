#!/usr/bin/env python3
"""Unit tests for the independent packet verifier (PILOT-FOUNDRY-02 / N31b-09)."""

from __future__ import annotations

import pathlib
import shutil
import subprocess
import unittest

import verify_packet


class VerifyPacketTests(unittest.TestCase):
    def test_blake3_official_vectors(self) -> None:
        # Official BLAKE3 empty-input test vector
        self.assertEqual(
            verify_packet.blake3_hex(b""),
            "af1349b9f5f9a1a6a0404dea36dcc9499bcb25c9adc112b7cc9a93cae41f3262",
        )
        # Official BLAKE3 3-byte vector (0x00, 0x01, 0x02)
        self.assertEqual(
            verify_packet.blake3_hex(bytes([0, 1, 2])),
            "e1be4d7a8ab5560aa4199eea339849ba8e293d55ca0a81006726d184519e647f",
        )
        # Multi-chunk (>1024 bytes) and multi-level (>2048 bytes) cross-checked against b3sum if installed
        if shutil.which("b3sum"):
            for size in (1024, 1025, 2048, 2049, 10000):
                payload = bytes((i % 251) for i in range(size))
                expected = subprocess.check_output(
                    ["b3sum", "--no-names", "-"], input=payload
                ).decode("ascii").strip()
                self.assertEqual(verify_packet.blake3_hex(payload), expected, f"size={size}")

    def test_four_flags_strict_enforcement(self) -> None:
        valid = {
            "execution_authorized": False,
            "hardware_safety_signoff": False,
            "sim_to_real_certified": False,
            "fabrication_released": False,
        }
        errs: list[str] = []
        self.assertTrue(verify_packet.check_four_flags(valid, "test", errs))
        self.assertEqual(errs, [])

        # True flag rejected
        bad_true = dict(valid, fabrication_released=True)
        errs = []
        self.assertFalse(verify_packet.check_four_flags(bad_true, "test", errs))
        self.assertTrue(any("flag-true" in e for e in errs))

        # String "false" rejected
        bad_str = dict(valid, execution_authorized="false")
        errs = []
        self.assertFalse(verify_packet.check_four_flags(bad_str, "test", errs))
        self.assertTrue(any("flag-not-literal" in e for e in errs))

        # Missing key rejected
        bad_missing = {k: v for k, v in valid.items() if k != "fabrication_released"}
        errs = []
        self.assertFalse(verify_packet.check_four_flags(bad_missing, "test", errs))
        self.assertTrue(any("flag-missing" in e for e in errs))

    def test_card_fixture_is_valid_without_price(self) -> None:
        card_path = pathlib.Path(__file__).resolve().parent / "cards" / "CARD-ACT-PILOT-01.fcard"
        self.assertTrue(card_path.is_file())
        import json

        card = json.loads(card_path.read_text(encoding="utf-8"))
        self.assertEqual(card["schema"], "frob.card/1")
        self.assertEqual(card["id"], "CARD-ACT-PILOT-01")
        self.assertEqual(card["kind"], "actuator")
        self.assertIsNone(verify_packet.has_price_key(card))

    def test_nan_and_inf_props_fail_closed_and_json_safe(self) -> None:
        import json
        import math

        ref = {
            "volume_m3": 1.0e-3,
            "mass_kg": 2.7,
            "com_m": [0.0, 0.0, 0.0],
            "inertia_kgm2": [1.0e-3, 1.0e-3, 2.0e-3, 0.0, 0.0, 0.0],
        }
        cand_nan_mass = dict(ref, mass_kg=float("nan"))
        diff_mass = verify_packet.compare_props(ref, cand_nan_mass, 0.1)
        self.assertFalse(math.isfinite(diff_mass["max_rel_diff"]))

        cand_nan_inertia = dict(ref, inertia_kgm2=[float("nan"), 1.0e-3, 2.0e-3, 0.0, 0.0, 0.0])
        diff_inertia = verify_packet.compare_props(ref, cand_nan_inertia, 0.1)
        self.assertFalse(math.isfinite(diff_inertia["max_rel_diff"]))

        self.assertFalse(math.isfinite(verify_packet._max_rel(0.0, float("nan"))))
        encoded = json.dumps(verify_packet._json_safe(diff_mass), sort_keys=True, allow_nan=False)
        self.assertIn('"max_rel_diff": null', encoded)

    def test_volume_mismatch_unmanifested_escape_and_corrupt_geometry_fail_closed(self) -> None:
        import json
        import math
        import tempfile

        ref = {
            "volume_m3": 1.0e-3,
            "mass_kg": 2.7,
            "com_m": [0.0, 0.0, 0.0],
            "inertia_kgm2": [1.0e-3, 1.0e-3, 2.0e-3, 0.0, 0.0, 0.0],
        }
        # Corrupted or missing volume_m3 must never compare as 0.0 rel diff
        bad_vol = dict(ref, volume_m3=-999.0)
        self.assertGreater(verify_packet.compare_props(ref, bad_vol, 0.1)["max_rel_diff"], 1.0)
        missing_vol = {k: v for k, v in ref.items() if k != "volume_m3"}
        self.assertFalse(math.isfinite(verify_packet.compare_props(ref, missing_vol, 0.1)["max_rel_diff"]))

        # End-to-end verify_packet: unmanifested traversal path & corrupt geometry both return structured ok=False
        cards_dir = pathlib.Path(__file__).resolve().parent / "cards"
        flags = {
            "execution_authorized": False,
            "hardware_safety_signoff": False,
            "sim_to_real_certified": False,
            "fabrication_released": False,
        }
        with tempfile.TemporaryDirectory() as td:
            root = pathlib.Path(td)
            pkt = root / "pkt"
            pkt.mkdir()
            (root / "escape.stl").write_bytes(b"not-valid-stl")

            def write_sec(name: str, obj: dict) -> dict:
                raw = json.dumps(obj, sort_keys=True).encode("utf-8")
                (pkt / name).write_bytes(raw)
                return {"path": name, "size": len(raw), "blake3": verify_packet.blake3_hex(raw)}

            (pkt / "bad.stl").write_bytes(b"short")
            bad_stl_bytes = (pkt / "bad.stl").read_bytes()
            files_entries = [
                write_sec(
                    "parts.json",
                    {
                        "authorization": flags,
                        "purchased_parts": [{"id": "act-1", "card_ref": "CARD-ACT-PILOT-01", "quantity": 1}],
                        "made_parts": [
                            {
                                "id": "tube",
                                "r_outer_m": 0.05,
                                "r_inner_m": 0.04,
                                "length_m": 0.20,
                                "sides": 16,
                                "density_kg_m3": 2700.0,
                                "triangles": 64,
                                "geometry": {
                                    "stl": "bad.stl",
                                    "3mf": "../escape.stl",
                                    "glb": "missing_unlisted.glb",
                                    "step": "missing_unlisted.step",
                                },
                            }
                        ],
                    },
                ),
                write_sec("mass.json", {"authorization": flags, "model_mass": ref, "formats": {}}),
                write_sec("tolerances.json", {"authorization": flags, "features": [{"id": "f1"}]}),
                write_sec("harness.json", {"authorization": flags, "nets": [{"ends": ["a", "b"]}]}),
                write_sec("schedule.json", {"authorization": flags, "joints": [{"actuator_card": "CARD-ACT-PILOT-01", "quantity": 1}]}),
                write_sec("fab.json", {"authorization": flags, "feasible": True}),
                {"path": "bad.stl", "size": len(bad_stl_bytes), "blake3": verify_packet.blake3_hex(bad_stl_bytes)},
            ]
            manifest = {
                "schema": "frob.build/1",
                "units": "SI",
                "reality": "no-claim",
                "review": "no-claim",
                "exploratory": False,
                "pilot_artifact": True,
                "authorization": flags,
                "files": files_entries,
            }
            (pkt / "manifest.json").write_text(json.dumps(manifest), encoding="utf-8")

            res = verify_packet.verify_packet(pkt, cards_dir, 1e-6)
            self.assertFalse(res["ok"])
            self.assertTrue(any("failed to parse stl geometry" in e for e in res["errors"]), res["errors"])
            self.assertTrue(any("geometry path not normalized for 3mf" in e for e in res["errors"]), res["errors"])
            self.assertTrue(any("not listed in manifest.json" in e for e in res["errors"]), res["errors"])


if __name__ == "__main__":
    unittest.main()
