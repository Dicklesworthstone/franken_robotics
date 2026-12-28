#!/usr/bin/env python3
"""Unit tests for tools/pilots/sinew_hydraulic.py (N15b-21 / PILOT-SINEW-02)."""

from __future__ import annotations

import json
import math
import pathlib
import subprocess
import sys
import unittest

TOOLS_DIR = pathlib.Path(__file__).resolve().parent
sys.path.insert(0, str(TOOLS_DIR))
import sinew_hydraulic as sh  # noqa: E402


class SinewHydraulicPilotTests(unittest.TestCase):
    def test_hand_values_match_registered_sets(self) -> None:
        h1 = sh.hand_values(sh.PARAM_SETS["set1"])
        self.assertAlmostEqual(h1["p_L_pa"], 5.0e6, places=6)
        self.assertLess(abs(h1["Q_m3_s"] - 1.345e-4) / 1.345e-4, 1e-3)
        self.assertLess(abs(h1["v_m_s"] - 0.1345) / 0.1345, 1e-3)
        self.assertLess(abs(h1["P_in_w"] - 1345.0) / 1345.0, 1e-3)
        self.assertLess(abs(h1["P_mech_w"] - 672.5) / 672.5, 1e-3)
        self.assertLess(abs(h1["P_orifice_w"] - 672.5) / 672.5, 1e-3)
        self.assertAlmostEqual(h1["P_in_w"], h1["P_mech_w"] + h1["P_orifice_w"], places=9)
        self.assertLess(abs(h1["omega_c_rad_s"] - 837.0) / 837.0, 1e-3)

        h2 = sh.hand_values(sh.PARAM_SETS["set2_nominal"])
        self.assertAlmostEqual(h2["p_L_pa"], 4.0e6, places=6)
        self.assertLess(abs(h2["v_m_s"] - 0.1473) / 0.1473, 1e-3)
        self.assertLess(abs(h2["P_in_w"] - 736.7) / 736.7, 1e-3)
        self.assertLess(abs(h2["P_mech_w"] - 294.7) / 294.7, 1e-3)
        self.assertLess(abs(h2["P_orifice_w"] - 442.0) / 442.0, 1e-3)
        self.assertAlmostEqual(h2["P_in_w"], h2["P_mech_w"] + h2["P_orifice_w"], places=9)
        self.assertLess(abs(h2["omega_c_rad_s"] - 592.0) / 592.0, 1e-3)

        h2d = sh.hand_values(sh.PARAM_SETS["set2_double_load"])
        self.assertAlmostEqual(h2d["p_L_pa"], 8.0e6, places=6)
        self.assertLess(abs(h2d["v_m_s"] - 0.0850) / 0.0850, 1e-3)
        self.assertAlmostEqual(h2d["v_m_s"], h2["v_m_s"] * math.sqrt(2.0 / 6.0), places=12)

    def test_discrete_gradient_identity_exact(self) -> None:
        rho0 = 850.0
        beta = 1.4e9
        V0 = 1.0e-4
        V1 = 1.0027e-4
        M0 = rho0 * V0 * math.exp(3.0e6 / beta)
        M1 = rho0 * V1 * math.exp(5.0e6 / beta)
        h_bar, p_bar, _p_eff = sh.discrete_gradient_u(M0, V0, M1, V1, rho0, beta)
        dU = sh.elastic_energy(M1, V1, rho0, beta) - sh.elastic_energy(M0, V0, rho0, beta)
        recon = h_bar * (M1 - M0) - p_bar * (V1 - V0)
        work_scale = max(abs(h_bar * (M1 - M0)), abs(p_bar * (V1 - V0)), 1e-12)
        self.assertLess(abs(dU - recon) / work_scale, 1e-12)
        self.assertLess(abs(dU - recon) / max(abs(dU), 1e-12), 1e-12)
        # Constant-pressure steady state has zero O(dV^2) bias on p_bar (only f64 log/exp roundoff)
        M_const = rho0 * V1 * math.exp(3.0e6 / beta)
        _h_c, p_c, _pe_c = sh.discrete_gradient_u(M0, V0, M_const, V1, rho0, beta)
        self.assertLess(abs(p_c - 3.0e6) / 3.0e6, 1e-12)

    def test_full_pilot_port_balance_and_steady_speeds(self) -> None:
        rep = sh.run_pilot()
        s = rep["summary"]
        self.assertEqual(s["verdict"], "falsifier-rejected")
        self.assertTrue(s["all_balance_close"])
        self.assertTrue(s["all_speeds_within_0p5pct"])
        self.assertTrue(s["all_negative_controls_caught"])
        self.assertLess(s["max_rel_step_residual_settled"], 1e-9)
        self.assertLess(s["max_accum_rel_residual"], 1e-6)
        self.assertLess(s["max_speed_rel_err"], 0.005)

        r2 = rep["runs"]["set2_h0p1ms"]
        self.assertAlmostEqual(r2["final_p_mpa"], 4.0, places=4)
        self.assertLess(r2["continuity_rel_err"], 1e-9)

        # Diagnostic confirms why naive variable-V balance misses by ~1e-3 without enthalpy flux
        diag = rep["naive_varv_diagnostic"]
        self.assertGreater(diag["max_rel_step_residual_settled"], 1e-4)

    def test_all_four_negative_controls_return_nonzero(self) -> None:
        script = TOOLS_DIR / "sinew_hydraulic.py"
        for plant in ("explicit-pressure", "reverse-sign", "supply-pressure-loss", "laminar-orifice"):
            proc = subprocess.run(
                [sys.executable, "-I", "-B", str(script), "--plant", plant],
                capture_output=True,
                text=True,
                check=False,
            )
            self.assertEqual(proc.returncode, 1, f"{plant}: expected exit 1, stderr={proc.stderr}")
            self.assertIn(f"PLANT CAUGHT {plant}:", proc.stderr)
            data = json.loads(proc.stdout)
            self.assertTrue(data["caught"], f"{plant}: expected caught=True")

    def test_d0_repeatability_byte_equal(self) -> None:
        a = json.dumps(sh.run_pilot(), indent=2, sort_keys=True)
        b = json.dumps(sh.run_pilot(), indent=2, sort_keys=True)
        self.assertEqual(a, b)

    def test_orifice_flow_laminar_honors_dp_ref(self) -> None:
        q_default = sh.orifice_flow_laminar(1.0e6, 0.62, 2.0e-6, 850.0)
        q_10k = sh.orifice_flow_laminar(1.0e6, 0.62, 2.0e-6, 850.0, dp_ref=1.0e4)
        q_5m = sh.orifice_flow_laminar(1.0e6, 0.62, 2.0e-6, 850.0, dp_ref=5.0e6)
        self.assertAlmostEqual(q_default, q_10k, places=15)
        self.assertAlmostEqual(q_10k / q_5m, math.sqrt(500.0), places=12)
        with self.assertRaises(ValueError):
            sh.orifice_flow_laminar(1.0e6, 0.62, 2.0e-6, 850.0, dp_ref=0.0)


if __name__ == "__main__":
    unittest.main()
