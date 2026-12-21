#!/usr/bin/env python3
"""Unit tests for tools/pilots/sinew_rotor_hover.py (N15b-22 / PILOT-SINEW-03)."""

from __future__ import annotations

import json
import pathlib
import subprocess
import sys
import unittest

TOOLS_DIR = pathlib.Path(__file__).resolve().parent
sys.path.insert(0, str(TOOLS_DIR))
import sinew_rotor_hover as srh  # noqa: E402


class SinewRotorHoverPilotTests(unittest.TestCase):
    def test_hand_hover_values_match_spec(self) -> None:
        hv = srh.hand_hover_values()
        self.assertAlmostEqual(hv["thrust_per_rotor_n"], 4.905, places=6)
        self.assertLess(abs(hv["omega_rad_s"] - 1030.6) / 1030.6, 1e-3)
        self.assertLess(abs(hv["v_i_m_s"] - 7.983) / 7.983, 1e-3)
        self.assertLess(abs(hv["P_i_per_rotor_w"] - 39.156) / 39.156, 1e-3)
        self.assertLess(abs(hv["P_i_total_w"] - 156.62) / 156.62, 1e-3)
        self.assertLess(abs(hv["P_shaft_per_rotor_w"] - 55.937) / 55.937, 1e-3)
        self.assertLess(abs(hv["P_shaft_total_w"] - 223.75) / 223.75, 1e-3)
        self.assertLess(abs(hv["Q_aero_per_rotor_nm"] - 0.05428) / 0.05428, 1e-3)
        self.assertLess(abs(hv["rotor_ke_per_rotor_j"] - 10.621) / 10.621, 1e-3)

    def test_axial_flow_ledger_closes_and_settled_tolerances_pass(self) -> None:
        rep = srh.run_pilot()
        s = rep["summary"]
        self.assertEqual(s["verdict"], "falsifier-rejected")
        self.assertTrue(s["axial_ledger_closes"])
        self.assertTrue(s["settled_thrust_within_1e6"])
        self.assertTrue(s["settled_power_within_1e5"])
        self.assertTrue(s["both_negative_controls_caught"])
        self.assertLess(s["axial_accum_residual_rel"], 1e-12)

        # Hover-only climb residual must match ~ -m*g*dh = -3.924 J (~1.75e-3 of shaft energy)
        self.assertLess(abs(s["hover_only_residual_j"] - (-3.924)), 0.05)
        self.assertGreater(s["hover_only_residual_rel"], 1e-3)

        # No-air-port deficit must equal almost all of the ~2,237 J shaft energy
        self.assertGreater(s["no_air_port_residual_j"], 2200.0)
        self.assertGreater(s["no_air_port_residual_rel"], 0.99)

    def test_negative_controls_cli_return_nonzero(self) -> None:
        script = TOOLS_DIR / "sinew_rotor_hover.py"
        for plant in ("hover-only-inflow", "no-air-port"):
            proc = subprocess.run(
                [sys.executable, "-I", "-B", str(script), "--plant", plant],
                capture_output=True,
                text=True,
                check=False,
            )
            self.assertEqual(proc.returncode, 1, f"{plant}: expected exit 1, stderr={proc.stderr}")
            self.assertIn(f"PLANT CAUGHT {plant}:", proc.stderr)
            data = json.loads(proc.stdout)
            self.assertTrue(data["caught"])

    def test_d0_repeatability_byte_equal(self) -> None:
        a = json.dumps(srh.run_pilot(), indent=2, sort_keys=True)
        b = json.dumps(srh.run_pilot(), indent=2, sort_keys=True)
        self.assertEqual(a, b)


if __name__ == "__main__":
    unittest.main()
