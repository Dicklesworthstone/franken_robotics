#!/usr/bin/env python3
"""Unit tests for PILOT-FREEPERIOD-01 (N22c-35) autonomous periodic-orbit pilot."""

from __future__ import annotations

import math
import unittest

import numpy as np

from free_period_pilot import (
    CG_A,
    CG_B,
    CG_L,
    CG_M,
    CG_MH,
    COMPASS_DG,
    GRAVITY,
    compass_gait_energy,
    compass_gait_impact_matrices,
    compass_gait_integrate_var,
    compass_gait_jac_x,
    compass_gait_reset_and_jac,
    compass_gait_rhs,
    planar_exact_radius,
    planar_integrate_variational,
    rimless_closed_form,
    run_compass_gait,
    run_pilot,
    run_planar_case,
    run_rimless_wheel,
    saltation_matrix,
    section_projection,
)


class FreePeriodPilotTests(unittest.TestCase):
    def test_planar_closed_forms(self) -> None:
        self.assertAlmostEqual(math.exp(-math.pi), 0.04321391826377226, places=12)
        self.assertAlmostEqual(math.exp(-2.0 * math.pi), 0.0018674427317079888, places=12)
        r_half = run_planar_case(0.5)
        r_one = run_planar_case(1.0)
        self.assertAlmostEqual(r_half["multiplier_section"][0]["re"], 0.04321391826377226, places=9)
        self.assertAlmostEqual(r_half["multiplier_bordered"][0]["re"], 0.04321391826377226, places=9)
        self.assertAlmostEqual(r_one["multiplier_section"][0]["re"], 0.0018674427317079888, places=9)
        self.assertAlmostEqual(r_one["multiplier_bordered"][0]["re"], 0.0018674427317079888, places=9)
        self.assertLess(r_one["dr_dmu_error"], 1e-9)
        self.assertLess(r_one["dT_dmu_error"], 1e-9)
        self.assertLess(abs(r_one["clock_forced_det_I_minus_M"]), 1e-12)

    def test_planar_flow_solution(self) -> None:
        for mu, r0, t_end in ((0.5, 0.2, 2.3), (1.0, 1.7, 4.1), (2.0, 0.8, 1.9)):
            xf, _, _ = planar_integrate_variational(np.array([r0, 0.0]), t_end, mu)
            r_num = math.hypot(float(xf[0]), float(xf[1]))
            r_exact = planar_exact_radius(r0, mu, t_end)
            self.assertLess(abs(r_num - r_exact), 1e-12)
            # Angle increases linearly at rate 1 rad/s
            self.assertLess(abs(float(xf[0]) - r_exact * math.cos(t_end)), 1e-12)
            self.assertLess(abs(float(xf[1]) - r_exact * math.sin(t_end)), 1e-12)

    def test_rimless_fixed_point(self) -> None:
        cf = rimless_closed_form(alpha=math.pi / 8.0, length_m=1.0, slope_rad=0.08, g=9.81)
        self.assertAlmostEqual(cf["omega_star_sq"], 1.2000, places=3)
        self.assertAlmostEqual(cf["exact_multiplier"], 0.5, places=15)
        res = run_rimless_wheel()
        self.assertLess(abs(res["omega_star_sq_section"] - cf["omega_star_sq"]), 1e-12)
        self.assertLess(res["closed_form_error"], 1e-9)
        self.assertLess(res["form_disagreement"], 1e-9)
        self.assertAlmostEqual(res["trivial_multiplier_bordered"]["re"], 1.0, places=9)

    def test_saltation_bouncing_ball(self) -> None:
        # State x = [y, v], guard g(x) = y = 0 (Dg = [1, 0]), reset R(y, v) = (y, -r*v),
        # f^- = [v^-, -g], f^+ = [-r*v^-, -g].
        # Exact saltation matrix: Xi = [[-r, 0], [-(1 + r)*g / v^-, -r]], det(Xi) = r^2.
        for r_rest in (0.6, 0.85, 1.0):
            v_minus = -3.4
            dr = np.array([[1.0, 0.0], [0.0, -r_rest]], dtype=np.float64)
            dg = np.array([1.0, 0.0], dtype=np.float64)
            f_minus = np.array([v_minus, -GRAVITY], dtype=np.float64)
            f_plus = np.array([-r_rest * v_minus, -GRAVITY], dtype=np.float64)
            xi = saltation_matrix(dr, f_minus, f_plus, dg)
            expected = np.array(
                [[-r_rest, 0.0], [-(1.0 + r_rest) * GRAVITY / v_minus, -r_rest]],
                dtype=np.float64,
            )
            np.testing.assert_allclose(xi, expected, rtol=1e-14, atol=1e-14)
            self.assertAlmostEqual(float(np.linalg.det(xi)), r_rest * r_rest, places=14)

    def test_projection_removes_flow_direction(self) -> None:
        for f, dg in (
            (np.array([0.4, 2.5]), np.array([0.0, 1.0])),
            (np.array([-1.2, -0.9, 3.1, -2.0]), COMPASS_DG),
        ):
            proj = section_projection(f, dg)
            np.testing.assert_allclose(proj @ f, np.zeros_like(f), atol=1e-14)
            # Projection is idempotent: P^2 = P
            np.testing.assert_allclose(proj @ proj, proj, atol=1e-14)

    def test_compass_gait_first_principles_and_jacobians(self) -> None:
        # 1. Verify analytic swing ODE Jacobian and reset Jacobian against central differences.
        x = np.array([-0.28, 0.19, -1.35, -1.02], dtype=np.float64)
        j_ana = compass_gait_jac_x(x)
        eps = 1e-7
        j_fd = np.zeros((4, 4), dtype=np.float64)
        for k in range(4):
            dx = np.zeros(4)
            dx[k] = eps
            j_fd[:, k] = (compass_gait_rhs(x + dx) - compass_gait_rhs(x - dx)) / (2.0 * eps)
        np.testing.assert_allclose(j_ana, j_fd, rtol=1e-7, atol=1e-8)

        x_m = np.array([0.21, -0.3147, -1.1, -1.45], dtype=np.float64)
        xp, dr_ana = compass_gait_reset_and_jac(x_m)
        dr_fd = np.zeros((4, 4), dtype=np.float64)
        for k in range(4):
            dx = np.zeros(4)
            dx[k] = eps
            dr_fd[:, k] = (
                compass_gait_reset_and_jac(x_m + dx)[0] - compass_gait_reset_and_jac(x_m - dx)[0]
            ) / (2.0 * eps)
        np.testing.assert_allclose(dr_ana, dr_fd, rtol=1e-7, atol=1e-8)

        # 2. Verify Q^+, Q^- independently from sum_i (r_i - p_pivot) x (m_i v_i) for all 3 masses.
        tns, ts, wns, ws = x_m.tolist()
        two_alpha = tns - ts
        qp, qm = compass_gait_impact_matrices(two_alpha)
        wns_p, ws_p = xp[2], xp[3]
        # Pre-impact positions and velocities relative to old stance foot (0, 0)
        p_hip = np.array([-CG_L * math.sin(ts), CG_L * math.cos(ts)])
        v_hip = np.array([-CG_L * math.cos(ts) * ws, -CG_L * math.sin(ts) * ws])
        p_s = np.array([-CG_A * math.sin(ts), CG_A * math.cos(ts)])
        v_s = np.array([-CG_A * math.cos(ts) * ws, -CG_A * math.sin(ts) * ws])
        p_ns = p_hip + np.array([CG_B * math.sin(tns), -CG_B * math.cos(tns)])
        v_ns = v_hip + np.array([CG_B * math.cos(tns) * wns, CG_B * math.sin(tns) * wns])
        p_foot = p_hip + np.array([CG_L * math.sin(tns), -CG_L * math.cos(tns)])

        def cross2(r: np.ndarray, v: np.ndarray) -> float:
            return float(r[0] * v[1] - r[1] * v[0])

        l_foot_pre = (
            CG_M * cross2(p_s - p_foot, v_s)
            + CG_MH * cross2(p_hip - p_foot, v_hip)
            + CG_M * cross2(p_ns - p_foot, v_ns)
        )
        l_hip_pre = CG_M * cross2(p_s - p_hip, v_s)

        # Post-impact (new stance is old swing at angle ts_p = tns, new swing at tns_p = ts)
        tns_p, ts_p = ts, tns
        p_hip_p = np.array([-CG_L * math.sin(ts_p), CG_L * math.cos(ts_p)])
        v_hip_p = np.array([-CG_L * math.cos(ts_p) * ws_p, -CG_L * math.sin(ts_p) * ws_p])
        p_s_p = np.array([-CG_A * math.sin(ts_p), CG_A * math.cos(ts_p)])
        v_s_p = np.array([-CG_A * math.cos(ts_p) * ws_p, -CG_A * math.sin(ts_p) * ws_p])
        p_ns_p = p_hip_p + np.array([CG_B * math.sin(tns_p), -CG_B * math.cos(tns_p)])
        v_ns_p = v_hip_p + np.array([CG_B * math.cos(tns_p) * wns_p, CG_B * math.sin(tns_p) * wns_p])

        l_foot_post = (
            CG_M * cross2(p_s_p, v_s_p)
            + CG_MH * cross2(p_hip_p, v_hip_p)
            + CG_M * cross2(p_ns_p, v_ns_p)
        )
        l_hip_post = CG_M * cross2(p_ns_p - p_hip_p, v_ns_p)
        self.assertAlmostEqual(l_foot_pre, l_foot_post, places=13)
        self.assertAlmostEqual(l_hip_pre, l_hip_post, places=13)
        np.testing.assert_allclose(qp @ np.array([wns_p, ws_p]), qm @ np.array([wns, ws]), atol=1e-13)

        # 3. Verify total mechanical energy is conserved during swing.
        x_end, _ = compass_gait_integrate_var(x, 0.25)
        self.assertLess(abs(compass_gait_energy(x_end) - compass_gait_energy(x)), 1e-12)

    def test_full_pilot_and_negative_controls(self) -> None:
        rep = run_pilot(variant="none")
        self.assertEqual(rep["verdict"], "falsifier-rejected")
        self.assertLess(rep["summary"]["max_form_disagreement"], 1e-6)
        self.assertLess(rep["summary"]["max_planar_closed_form_error"], 1e-9)
        self.assertLess(rep["summary"]["max_planar_param_sens_error"], 1e-9)
        self.assertLess(rep["summary"]["max_planar_clock_forced_det"], 1e-12)
        self.assertLess(rep["summary"]["rimless_closed_form_error"], 1e-9)
        self.assertLess(rep["summary"]["compass_max_ref_disagreement"], 1e-6)
        self.assertTrue(rep["controls"]["clock_forced_singular_all_mu"])
        self.assertTrue(rep["controls"]["no_saltation_rimless_caught"])
        self.assertTrue(rep["controls"]["no_saltation_compass_caught"])

        # Plastic heel strike must dissipate the exact downhill potential drop per stride.
        cg = rep["compass_gait"]
        x_post = cg["fixed_point_post_impact"]
        half_interleg = 0.5 * abs(x_post[1] - x_post[0])
        m_total = CG_MH + 2.0 * CG_M
        drop_j = m_total * GRAVITY * (2.0 * CG_L * math.sin(half_interleg)) * math.sin(math.radians(3.0))
        self.assertGreater(cg["impact_energy_loss_J"], 1.0)
        self.assertAlmostEqual(cg["impact_energy_loss_J"], drop_j, places=11)
        self.assertLess(cg["stride_energy_closure_J"], 1e-12)

        # Mutant control: omitting saltation matrix breaks agreement on hybrid systems.
        mut_rim = run_rimless_wheel(omit_saltation=True)
        self.assertGreater(mut_rim["form_disagreement"], 1e-6)
        mut_cg = run_compass_gait(omit_saltation=True)
        self.assertGreater(mut_cg["form_disagreement"], 1e-6)

    def test_tangent_basis_and_late_guard_bracketing(self) -> None:
        from decimal import Decimal, localcontext
        from free_period_pilot import (
            CG_EXT_DIGITS,
            _cg_return_map_dec,
            _dec_pi,
            orthonormal_tangent_basis,
        )

        # Axis-aligned normal must produce an exact orthonormal n x (n-1) tangent basis.
        for normal in (np.array([1.0, 0.0, 0.0, 0.0]), COMPASS_DG):
            basis = orthonormal_tangent_basis(normal)
            self.assertEqual(basis.shape, (4, 3))
            np.testing.assert_allclose(basis.T @ basis, np.eye(3), atol=1e-14)
            np.testing.assert_allclose(normal @ basis, np.zeros(3), atol=1e-14)

        # Shifting t_guess slightly past heel strike exercises g_lo <= 0 re-bracketing
        # without re-running the full 48-digit Newton reference inside this unit test.
        with localcontext() as ctx:
            ctx.prec = CG_EXT_DIGITS
            gamma_dec = Decimal(3) * _dec_pi() / Decimal(180)
            g_dec = Decimal("9.81")
            s0 = [
                Decimal("0.21873128000501417"),
                Decimal("-0.3773739489071994"),
                Decimal("-1.0923835898836027"),
            ]
            t_seed = Decimal("0.7355936559454878")
            p_ok, t_ok = _cg_return_map_dec(s0, t_seed, gamma_dec, g_dec)
            p_late, t_late = _cg_return_map_dec(s0, t_seed + Decimal("3e-3"), gamma_dec, g_dec)
            self.assertLess(abs(t_late - t_ok), Decimal("1e-25"))
            for a, b in zip(p_late, p_ok, strict=True):
                self.assertLess(abs(a - b), Decimal("1e-24"))

    def test_numpy_dopri5_fallback_accuracy_and_events(self) -> None:
        from free_period_pilot import _dopri5_solve_ivp

        # Harmonic oscillator y'' + y = 0: exact y(t) = [cos(t), -sin(t)].
        def harmonic(_t: float, y: np.ndarray) -> np.ndarray:
            return np.array([y[1], -y[0]], dtype=np.float64)

        sol = _dopri5_solve_ivp(
            harmonic,
            (0.0, 2.0 * math.pi),
            np.array([1.0, 0.0], dtype=np.float64),
            rtol=1e-13,
            atol=1e-15,
        )
        self.assertTrue(sol.success)
        self.assertLess(abs(float(sol.y[0, -1]) - 1.0), 1e-12)
        self.assertLess(abs(float(sol.y[1, -1])), 1e-12)

        # Directional terminal event: sin(t) = -y[1] crosses 0 upward at t = 2*pi (ignores t=0 and t=pi).
        def rise_guard(t: float, y: np.ndarray) -> float:
            return 1.0 if t < 0.5 else float(-y[1])

        rise_guard.terminal = True  # type: ignore[attr-defined]
        rise_guard.direction = 1.0  # type: ignore[attr-defined]

        sol_ev = _dopri5_solve_ivp(
            harmonic,
            (0.0, 8.0),
            np.array([1.0, 0.0], dtype=np.float64),
            events=rise_guard,
            rtol=1e-13,
            atol=1e-15,
        )
        self.assertTrue(sol_ev.success)
        self.assertEqual(len(sol_ev.t_events[0]), 1)
        self.assertLess(abs(float(sol_ev.t_events[0][0]) - 2.0 * math.pi), 1e-13)

        # Non-terminal event that lands directly on Step 1's grid zero (t = 0.01) must fire exactly once.
        def linear_ode(_t: float, _y: np.ndarray) -> np.ndarray:
            return np.array([1.0], dtype=np.float64)

        def exact_zero_guard(_t: float, y: np.ndarray) -> float:
            return float(y[0]) - 0.01

        exact_zero_guard.terminal = False  # type: ignore[attr-defined]
        exact_zero_guard.direction = 1.0  # type: ignore[attr-defined]

        sol_lin = _dopri5_solve_ivp(
            linear_ode,
            (0.0, 0.2),
            np.array([0.0], dtype=np.float64),
            events=exact_zero_guard,
            rtol=1e-13,
            atol=1e-15,
        )
        self.assertTrue(sol_lin.success)
        self.assertEqual(len(sol_lin.t_events[0]), 1)
        self.assertAlmostEqual(float(sol_lin.t_events[0][0]), 0.01, places=14)

        # Non-finite initial derivative must fail cleanly with success=False.
        def bad_init_ode(_t: float, _y: np.ndarray) -> np.ndarray:
            return np.array([float("nan")], dtype=np.float64)

        sol_bad_init = _dopri5_solve_ivp(
            bad_init_ode,
            (0.0, 0.5),
            np.array([0.0], dtype=np.float64),
        )
        self.assertFalse(sol_bad_init.success)

        # Transient non-finite trial step (e.g. stiff barrier outside domain) must shrink h and recover.
        def barrier_ode(_t: float, y: np.ndarray) -> np.ndarray:
            if float(y[0]) > 1.01:
                return np.array([float("nan")], dtype=np.float64)
            return np.array([1.0 - float(y[0])], dtype=np.float64)

        sol_barrier = _dopri5_solve_ivp(
            barrier_ode,
            (0.0, 1.0),
            np.array([0.999], dtype=np.float64),
            rtol=1e-11,
            atol=1e-13,
        )
        self.assertTrue(sol_barrier.success)
        expected_barrier = 1.0 - 0.001 * math.exp(-1.0)
        self.assertLess(abs(float(sol_barrier.y[0, -1]) - expected_barrier), 1e-10)

        # Finite-time blowup (y' = y^2, y(0) = 1 -> blows up at t = 1) must return success=False,
        # never silently truncate with success=True on step-size underflow.
        def blowup_ode(_t: float, y: np.ndarray) -> np.ndarray:
            return np.array([float(y[0]) * float(y[0])], dtype=np.float64)

        sol_blowup = _dopri5_solve_ivp(
            blowup_ode,
            (0.0, 2.0),
            np.array([1.0], dtype=np.float64),
            rtol=1e-9,
            atol=1e-11,
            max_steps=5000,
        )
        self.assertFalse(sol_blowup.success)
        self.assertLess(float(sol_blowup.t[-1]), 1.1)

    def test_dec_pi_converges_fast_and_accurately(self) -> None:
        import decimal
        import time
        from free_period_pilot import _dec_pi

        with decimal.localcontext() as ctx:
            ctx.prec = 48
            t0 = time.monotonic()
            pi_val = _dec_pi()
            dt_s = time.monotonic() - t0
        self.assertTrue(str(pi_val).startswith("3.141592653589793238462643383279502884197169399"))
        self.assertLess(dt_s, 0.5)


if __name__ == "__main__":
    unittest.main()
