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


if __name__ == "__main__":
    unittest.main()
