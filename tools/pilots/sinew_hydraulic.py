#!/usr/bin/env python3
"""Paper-scale port-Hamiltonian hydraulic cylinder pilot for N15b-21 (PILOT-SINEW-02, KA-336).

Pure standard-library Python, determinism class D0.
Models a single-acting hydraulic cylinder fed from constant supply pressure p_s through a
sharp-edged turbulent orifice against a constant load force F, with chamber compressibility
(bulk modulus beta = 1.4 GPa) and moving piston mass m = 20 kg.

Primary stepped model: exact open-control-volume variable-volume compressible port-Hamiltonian
formulation U(M, V) = beta * [M/rho0 - V * (1 + ln(M/(rho0*V)))] stepped with the exact
symmetrized Itoh-Abe discrete gradient (h_bar, -p_bar) and implicit midpoint piston momentum.
Also evaluates the fixed-compliance acoustic capacitor reference (C0 = V0/beta) and diagnoses
the naive variable-V model (without advected elastic-energy flux) plus all four registered
negative controls:
  - explicit-pressure
  - reverse-sign
  - supply-pressure-loss
  - laminar-orifice
"""

from __future__ import annotations

import argparse
import json
import math
import pathlib
import sys
from fractions import Fraction
from typing import Any

PER_STEP_RESIDUAL_TOL = 1e-9
ACCUM_RESIDUAL_TOL = 1e-6
SPEED_REL_TOL = 0.005
TRANSIENT_END_S = 0.5
DURATION_S = 2.0

PARAM_SETS: dict[str, dict[str, Any]] = {
    "set1": {
        "label": "Set 1 (primary)",
        "p_s": 10.0e6,
        "F": 5000.0,
        "A_p": 1.0e-3,
        "C_d": 0.62,
        "A_o": 2.0e-6,
        "rho": 850.0,
        "beta": 1.4e9,
        "m": 20.0,
        "x0": 0.1,
        "b": 0.0,
    },
    "set2_nominal": {
        "label": "Set 2 (nominal, F=2000 N)",
        "p_s": 10.0e6,
        "F": 2000.0,
        "A_p": 5.0e-4,
        "C_d": 0.62,
        "A_o": 1.0e-6,
        "rho": 850.0,
        "beta": 1.4e9,
        "m": 20.0,
        "x0": 0.1,
        "b": 0.0,
    },
    "set2_double_load": {
        "label": "Set 2 (double load, F=4000 N)",
        "p_s": 10.0e6,
        "F": 4000.0,
        "A_p": 5.0e-4,
        "C_d": 0.62,
        "A_o": 1.0e-6,
        "rho": 850.0,
        "beta": 1.4e9,
        "m": 20.0,
        "x0": 0.1,
        "b": 0.0,
    },
}


def hand_values(cfg: dict[str, Any]) -> dict[str, float]:
    """Closed-form steady state and start-of-stroke chamber frequency (b = 0)."""
    p_s = float(cfg["p_s"])
    F = float(cfg["F"])
    A_p = float(cfg["A_p"])
    C_d = float(cfg["C_d"])
    A_o = float(cfg["A_o"])
    rho = float(cfg["rho"])
    beta = float(cfg["beta"])
    m = float(cfg["m"])
    x0 = float(cfg["x0"])

    V0 = A_p * x0
    p_L = F / A_p
    dp = p_s - p_L
    if dp <= 0.0:
        raise ValueError(f"Load exceeds supply capacity: F={F}, p_s*A_p={p_s*A_p}")
    Q = C_d * A_o * math.sqrt(2.0 * dp / rho)
    v = Q / A_p
    P_in = p_s * Q
    P_mech = F * v
    P_orifice = dp * Q
    omega_c = math.sqrt(beta * A_p * A_p / (V0 * m))
    return {
        "V0_m3": V0,
        "p_L_pa": p_L,
        "dp_pa": dp,
        "Q_m3_s": Q,
        "v_m_s": v,
        "P_in_w": P_in,
        "P_mech_w": P_mech,
        "P_orifice_w": P_orifice,
        "omega_c_rad_s": omega_c,
    }


def _phi_exp(s: float) -> float:
    """Accurate evaluation of e^s - 1 - s without cancellation near s = 0."""
    if abs(s) < 0.05:
        term = 0.5 * s * s
        total = term
        for k in range(3, 12):
            term *= s / float(k)
            total += term
        return total
    return math.expm1(s) - s


def _ln_sinhc(z: float) -> float:
    """Accurate evaluation of ln(sinh(z) / z) without cancellation near z = 0."""
    az = abs(z)
    if az < 1e-3:
        z2 = z * z
        return z2 * (1.0 / 6.0 + z2 * (-1.0 / 180.0 + z2 * (1.0 / 2835.0)))
    return math.log(math.sinh(z) / z)


def _one_minus_z_coth(z: float) -> float:
    """Accurate evaluation of 1 - z / tanh(z) without cancellation near z = 0."""
    az = abs(z)
    if az < 1e-3:
        z2 = z * z
        return z2 * (-1.0 / 3.0 + z2 * (1.0 / 45.0 + z2 * (-2.0 / 945.0)))
    return 1.0 - z / math.tanh(z)


def specific_enthalpy(p: float, rho0: float, beta: float) -> float:
    """Exact specific hydraulic enthalpy h(p) = (beta / rho0) * (1 - exp(-p / beta))."""
    return -(beta / rho0) * math.expm1(-p / beta)


def elastic_energy(M: float, V: float, rho0: float, beta: float) -> float:
    """Exact Helmholtz elastic energy U(M, V) = beta * V * (exp(s) - 1 - s), s = ln(M/(rho0*V))."""
    s = math.log(M / (rho0 * V))
    return beta * V * _phi_exp(s)


def discrete_gradient_u(
    M0: float, V0: float, M1: float, V1: float, rho0: float, beta: float
) -> tuple[float, float, float]:
    """Exact steady-state-preserving discrete gradient (h_bar, p_bar, p_eff) of U(M, V):
      U(M1, V1) - U(M0, V0) = h_bar * (M1 - M0) - p_bar * (V1 - V0)
    identically for all (M0, V0) -> (M1, V1), with p_bar == p and h_bar == h(p)
    EXACTLY (zero O(dV^2) bias) whenever s1 == s0 (constant pressure steady state).
    """
    s0 = math.log(M0 / (rho0 * V0))
    s1 = math.log(M1 / (rho0 * V1))
    s_m = 0.5 * (s0 + s1)
    z = 0.5 * (s1 - s0)
    p_eff = beta * (s_m + _ln_sinhc(z))
    h_bar = specific_enthalpy(p_eff, rho0, beta)
    p_bar = beta * (s_m + _one_minus_z_coth(z))
    return h_bar, p_bar, p_eff


def orifice_flow_turbulent(dp: float, C_d: float, A_o: float, rho0: float) -> float:
    """Turbulent orifice volumetric flow Q = C_d * A_o * sign(dp) * sqrt(2*|dp|/rho0)."""
    if dp == 0.0:
        return 0.0
    mag = C_d * A_o * math.sqrt(2.0 * abs(dp) / rho0)
    return mag if dp > 0.0 else -mag


def orifice_flow_laminar(dp: float, C_d: float, A_o: float, rho0: float, dp_ref: float = 1.0e4) -> float:
    """Planted laminar orifice defect: linear conductance calibrated at reference drop dp_ref (default 10 kPa),
    grossly mispredicting steady flow at MPa pressures."""
    # Linearized conductance at reference drop dp_lam = dp_ref:
    # Q_lam = (C_d * A_o * sqrt(2 / (rho0 * dp_lam))) * dp
    dp_lam = float(dp_ref)
    if not math.isfinite(dp_lam) or dp_lam <= 0.0:
        raise ValueError(f"dp_ref must be positive, got {dp_ref!r}")
    g_lam = C_d * A_o * math.sqrt(2.0 / (rho0 * dp_lam))
    return g_lam * dp


def run_variable_volume_phs(
    cfg: dict[str, Any],
    h_frac: Fraction,
    duration_s: float = DURATION_S,
    mode: str = "exact",
    p_init: float = 0.0,
    v_init: float = 0.0,
) -> dict[str, Any]:
    """Step the variable-volume compressible port-Hamiltonian hydraulic cylinder.

    Modes:
      - "exact": exact open-control-volume discrete-gradient PHS (primary pilot model)
      - "supply-pressure-loss": planted defect booking orifice loss at p_s instead of (p_s - p)
      - "laminar-orifice": planted defect replacing turbulent sqrt orifice with laminar linear law
      - "reverse-sign": planted defect flipping orifice heat sign during reverse flow (p > p_s)
      - "naive-varv-balance": diagnostic running the exact step but checking the naive balance
        (p_s*Q vs F*v + (p_s - p)*Q + d(V*p^2/(2*beta))) to measure the moving-boundary error.
    """
    p_s = float(cfg["p_s"])
    F = float(cfg["F"])
    A_p = float(cfg["A_p"])
    C_d = float(cfg["C_d"])
    A_o = float(cfg["A_o"])
    rho0 = float(cfg["rho"])
    beta = float(cfg["beta"])
    m = float(cfg["m"])
    x0 = float(cfg["x0"])
    b = float(cfg["b"])

    h_step = float(h_frac)
    n_steps = int(Fraction(str(duration_s)) / h_frac)
    h_supply = specific_enthalpy(p_s, rho0, beta)

    x = 0.0
    v = v_init
    V = A_p * (x + x0)
    M = rho0 * V * math.exp(p_init / beta)
    p = p_init

    first_20_steps: list[dict[str, float | int]] = []
    max_rel_step_res_settled = 0.0
    worst_settled_step: dict[str, float | int] | None = None
    max_rel_step_res_all = 0.0
    min_orifice_heat = float("inf")

    sum_E_in = 0.0
    sum_E_mech = 0.0
    sum_E_orifice = 0.0
    sum_dE_stored = 0.0
    sum_residual = 0.0

    # Scalar 1D implicit elimination in s1 = p1 / beta (v1 is an exact closed-form function of s1!):
    # Since p_bar = p_bar(s0, s1) depends ONLY on (s0, s1) and NOT on V1:
    #   v1(s1) = (m*v0 + h*(A_p*p_bar - F - 0.5*b*v0)) / (m + 0.5*h*b)
    #   V1(s1) = A_p * (x0_step + 0.5*h*(v0 + v1) + x0)
    #   M1(s1) = rho0 * V1 * exp(s1)
    #   r(s1)  = (M1(s1) - M0) - h * rho0 * exp(p_eff/beta) * Q(p_s - p_eff) = 0
    # Strictly monotone in s1 -> fast secant/Newton with bracket safeguard to 1e-15!
    denom_v = m + 0.5 * h_step * b
    s = p_init / beta

    for step_idx in range(1, n_steps + 1):
        t_end = step_idx * h_step
        M0 = M
        V0 = V
        v0 = v
        x0_step = x
        s0 = s

        def eval_s1(s1: float) -> tuple[float, float, float, float, float, float, float, float]:
            s_m = 0.5 * (s0 + s1)
            z = 0.5 * (s1 - s0)
            p_eff = beta * (s_m + _ln_sinhc(z))
            h_bar = specific_enthalpy(p_eff, rho0, beta)
            p_bar = beta * (s_m + _one_minus_z_coth(z))
            v1 = (m * v0 + h_step * (A_p * p_bar - F - 0.5 * b * v0)) / denom_v
            v_mid = 0.5 * (v0 + v1)
            x1 = x0_step + h_step * v_mid
            V1 = A_p * (x1 + x0)
            M1 = rho0 * V1 * math.exp(s1)
            dp_eff = p_s - p_eff
            if mode == "laminar-orifice":
                Q_eff = orifice_flow_laminar(dp_eff, C_d, A_o, rho0)
            else:
                Q_eff = orifice_flow_turbulent(dp_eff, C_d, A_o, rho0)
            mdot = rho0 * math.exp(p_eff / beta) * Q_eff
            r_M = (M1 - M0) - h_step * mdot
            return r_M, M1, V1, x1, v1, h_bar, p_bar, Q_eff

        # Start from previous s0; Newton in 1D with finite-diff derivative, falling back to bracketed bisection
        s1 = s0
        r_val, M1, V1, x1, v1, h_bar, p_bar, Q_eff = eval_s1(s1)
        tol_M = max(abs(M0) * 1e-15, 1e-19)
        converged = abs(r_val) <= tol_M
        if not converged:
            for _ in range(25):
                ds = max(abs(s1) * 1e-7, 1e-10)
                r_plus = eval_s1(s1 + ds)[0]
                dr = (r_plus - r_val) / ds
                if abs(dr) < 1e-30:
                    break
                step_s = -r_val / dr
                # Damped step keeping s1 in physical range [-0.5, 0.5]
                alpha = 1.0
                accepted = False
                for _ls in range(12):
                    cand = s1 + alpha * step_s
                    if -0.5 < cand < 0.5:
                        rc = eval_s1(cand)
                        if abs(rc[0]) < abs(r_val) or abs(rc[0]) <= tol_M:
                            s1 = cand
                            r_val, M1, V1, x1, v1, h_bar, p_bar, Q_eff = rc
                            accepted = True
                            break
                    alpha *= 0.5
                if not accepted:
                    break
                if abs(r_val) <= tol_M:
                    converged = True
                    break
        if not converged:
            lo, hi = -0.2, 0.2
            rlo = eval_s1(lo)[0]
            rhi = eval_s1(hi)[0]
            if not (rlo <= 0.0 <= rhi):
                raise RuntimeError(f"Implicit bracket failed at step {step_idx}: rlo={rlo}, rhi={rhi}")
            for _ in range(90):
                mid = 0.5 * (lo + hi)
                rm = eval_s1(mid)
                if abs(rm[0]) <= tol_M or (hi - lo) <= 1e-15:
                    s1 = mid
                    r_val, M1, V1, x1, v1, h_bar, p_bar, Q_eff = rm
                    break
                if rm[0] < 0.0:
                    lo = mid
                else:
                    hi = mid

        v_mid = 0.5 * (v0 + v1)
        dx = x1 - x0_step
        dM = M1 - M0
        p1 = beta * s1
        s = s1

        dKE = 0.5 * m * (v1 - v0) * (v1 + v0)
        U0 = elastic_energy(M0, V0, rho0, beta)
        U1 = elastic_energy(M1, V1, rho0, beta)
        dU = U1 - U0

        if mode == "naive-varv-balance":
            # Diagnostic: book naive fixed-density port energies p_s*Q and (p_s-p)*Q with V*p^2/(2*beta)
            E_in = p_s * Q_eff * h_step
            E_mech = F * dx + b * v_mid * v_mid * h_step
            p_mid = 0.5 * (p + p1)
            E_orifice = (p_s - p_mid) * Q_eff * h_step
            dE_stored = dKE + (V1 * p1 * p1 - V0 * p * p) / (2.0 * beta)
        else:
            E_in = h_supply * dM
            E_mech = F * dx + b * v_mid * v_mid * h_step
            if mode == "supply-pressure-loss":
                # Planted defect: book orifice loss at full supply pressure p_s instead of (p_s - p)
                E_orifice = h_supply * dM
            elif mode == "reverse-sign":
                # Planted defect: drop sign() in dissipation so reverse flow gives negative orifice heat
                E_orifice = abs(h_supply - h_bar) * dM
            else:
                E_orifice = (h_supply - h_bar) * dM
            dE_stored = dKE + dU

        res = E_in - E_mech - E_orifice - dE_stored
        denom = max(abs(E_in), abs(E_mech) + abs(E_orifice), 1e-12)
        rel_res = abs(res) / denom

        if E_orifice < min_orifice_heat:
            min_orifice_heat = E_orifice
        if rel_res > max_rel_step_res_all:
            max_rel_step_res_all = rel_res
        if t_end >= TRANSIENT_END_S - 1e-12:
            if rel_res > max_rel_step_res_settled:
                max_rel_step_res_settled = rel_res
                worst_settled_step = {
                    "step": step_idx,
                    "t_s": round(t_end, 6),
                    "rel_residual": rel_res,
                    "residual_j": res,
                    "E_in_j": E_in,
                    "E_mech_j": E_mech,
                    "E_orifice_j": E_orifice,
                    "dE_stored_j": dE_stored,
                }

        sum_E_in += E_in
        sum_E_mech += E_mech
        sum_E_orifice += E_orifice
        sum_dE_stored += dE_stored
        sum_residual += res

        if step_idx <= 20:
            first_20_steps.append(
                {
                    "step": step_idx,
                    "t_s": round(t_end, 6),
                    "p_mpa": round(p1 / 1e6, 6),
                    "v_m_s": round(v1, 8),
                    "E_in_j": round(E_in, 10),
                    "E_mech_j": round(E_mech, 10),
                    "E_orifice_j": round(E_orifice, 10),
                    "dE_stored_j": round(dE_stored, 10),
                    "residual_j": float(f"{res:.6e}"),
                    "rel_residual": float(f"{rel_res:.6e}"),
                }
            )

        x = x1
        V = V1
        M = M1
        v = v1
        p = p1

    hv = hand_values(cfg)
    Q_final = orifice_flow_turbulent(p_s - p, C_d, A_o, rho0) if mode != "laminar-orifice" else orifice_flow_laminar(p_s - p, C_d, A_o, rho0)
    continuity_rel = abs(Q_final - A_p * v) / max(abs(Q_final), 1e-15)
    speed_rel_err = abs(v - hv["v_m_s"]) / hv["v_m_s"]
    accum_rel_res = abs(sum_residual) / max(abs(sum_E_in), 1e-12)

    return {
        "mode": mode,
        "h_s": h_step,
        "h_rational": f"{h_frac.numerator}/{h_frac.denominator}",
        "n_steps": n_steps,
        "duration_s": duration_s,
        "final_x_m": round(x, 8),
        "final_p_mpa": round(p / 1e6, 9),
        "final_v_m_s": round(v, 9),
        "closed_form_v_m_s": round(hv["v_m_s"], 9),
        "speed_rel_err": float(f"{speed_rel_err:.6e}"),
        "speed_within_0p5pct": speed_rel_err <= SPEED_REL_TOL,
        "final_Q_m3_s": float(f"{Q_final:.9e}"),
        "final_Ap_v_m3_s": float(f"{A_p * v:.9e}"),
        "continuity_rel_err": float(f"{continuity_rel:.6e}"),
        "total_E_in_j": round(sum_E_in, 8),
        "total_E_mech_j": round(sum_E_mech, 8),
        "total_E_orifice_j": round(sum_E_orifice, 8),
        "total_dE_stored_j": round(sum_dE_stored, 8),
        "total_residual_j": float(f"{sum_residual:.6e}"),
        "accum_rel_residual": float(f"{accum_rel_res:.6e}"),
        "max_rel_step_residual_settled": float(f"{max_rel_step_res_settled:.6e}"),
        "max_rel_step_residual_all": float(f"{max_rel_step_res_all:.6e}"),
        "min_orifice_heat_j": float(f"{min_orifice_heat:.6e}"),
        "balance_closes": (
            max_rel_step_res_settled <= PER_STEP_RESIDUAL_TOL
            and accum_rel_res <= ACCUM_RESIDUAL_TOL
            and min_orifice_heat >= -1e-15
        ),
        "worst_settled_step": worst_settled_step,
        "first_20_steps": first_20_steps,
    }


def run_fixed_compliance_phs(cfg: dict[str, Any], h_frac: Fraction, duration_s: float = DURATION_S) -> dict[str, Any]:
    """Fixed-compliance acoustic capacitor reference (C0 = V0/beta, implicit midpoint).

    Closes p_s*Q = F*v + (p_s - p)*Q + d(0.5*m*v^2 + V0*p^2/(2*beta)) to machine precision
    with steady-state stored energy change = 0 identically.
    """
    p_s = float(cfg["p_s"])
    F = float(cfg["F"])
    A_p = float(cfg["A_p"])
    C_d = float(cfg["C_d"])
    A_o = float(cfg["A_o"])
    rho0 = float(cfg["rho"])
    beta = float(cfg["beta"])
    m = float(cfg["m"])
    x0 = float(cfg["x0"])
    V0 = A_p * x0
    C0 = V0 / beta

    h_step = float(h_frac)
    n_steps = int(Fraction(str(duration_s)) / h_frac)
    p = 0.0
    v = 0.0
    sum_E_in = 0.0
    sum_E_mech = 0.0
    sum_E_orifice = 0.0
    sum_dE = 0.0
    sum_res = 0.0
    max_settled_rel = 0.0

    for step_idx in range(1, n_steps + 1):
        # Midpoint equations:
        # C0*(p1 - p0) = h * (Q(p_s - p_mid) - A_p * v_mid)
        # m*(v1 - v0)  = h * (A_p * p_mid - F)
        # Eliminating v1: v_mid = v0 + (h/(2*m))*(A_p * p_mid - F)
        # Scalar equation in p_mid:
        # g(p_mid) = 2*C0*(p_mid - p) - h * (Q(p_s - p_mid) - A_p * (v + (h/(2*m))*(A_p*p_mid - F))) = 0
        def g(pm: float) -> float:
            vm = v + (h_step / (2.0 * m)) * (A_p * pm - F)
            return 2.0 * C0 * (pm - p) - h_step * (orifice_flow_turbulent(p_s - pm, C_d, A_o, rho0) - A_p * vm)

        # Strictly increasing scalar function in pm -> bracket and bisection + Newton polish
        lo = -5.0 * p_s
        hi = 5.0 * p_s
        glo = g(lo)
        ghi = g(hi)
        if not (glo <= 0.0 <= ghi):
            raise RuntimeError(f"Bracket failed at step {step_idx}")
        for _ in range(90):
            mid = 0.5 * (lo + hi)
            gm = g(mid)
            if gm == 0.0 or (hi - lo) <= 1e-14 * max(abs(mid), 1.0):
                p_mid = mid
                break
            if gm < 0.0:
                lo = mid
            else:
                hi = mid
        else:
            p_mid = 0.5 * (lo + hi)

        p1 = 2.0 * p_mid - p
        v_mid = v + (h_step / (2.0 * m)) * (A_p * p_mid - F)
        v1 = 2.0 * v_mid - v
        Q_mid = orifice_flow_turbulent(p_s - p_mid, C_d, A_o, rho0)

        E_in = p_s * Q_mid * h_step
        E_mech = F * v_mid * h_step
        E_orifice = (p_s - p_mid) * Q_mid * h_step
        dE = 0.5 * m * (v1 - v) * (v1 + v) + 0.5 * C0 * (p1 - p) * (p1 + p)
        res = E_in - E_mech - E_orifice - dE
        rel = abs(res) / max(abs(E_in), 1e-12)
        if step_idx * h_step >= TRANSIENT_END_S - 1e-12 and rel > max_settled_rel:
            max_settled_rel = rel

        sum_E_in += E_in
        sum_E_mech += E_mech
        sum_E_orifice += E_orifice
        sum_dE += dE
        sum_res += res
        p, v = p1, v1

    hv = hand_values(cfg)
    Q_final = orifice_flow_turbulent(p_s - p, C_d, A_o, rho0)
    return {
        "h_s": h_step,
        "final_p_mpa": round(p / 1e6, 9),
        "final_v_m_s": round(v, 9),
        "speed_rel_err": float(f"{abs(v - hv['v_m_s']) / hv['v_m_s']:.6e}"),
        "steady_P_in_w": round(p_s * Q_final, 6),
        "steady_P_mech_w": round(F * v, 6),
        "steady_P_orifice_w": round((p_s - p) * Q_final, 6),
        "max_rel_step_residual_settled": float(f"{max_settled_rel:.6e}"),
        "accum_rel_residual": float(f"{abs(sum_res) / max(abs(sum_E_in), 1e-12):.6e}"),
    }


def run_plant(plant: str) -> tuple[bool, dict[str, Any]]:
    """Run one of the four registered negative controls. Returns (caught, payload)."""
    cfg = PARAM_SETS["set1"]
    if plant == "explicit-pressure":
        # Explicit Euler on stiff pressure state at h = 2 ms (omega_c * h = 1.67, dp/dt stiff)
        p_s = float(cfg["p_s"])
        F = float(cfg["F"])
        A_p = float(cfg["A_p"])
        C_d = float(cfg["C_d"])
        A_o = float(cfg["A_o"])
        rho0 = float(cfg["rho"])
        beta = float(cfg["beta"])
        m = float(cfg["m"])
        x0 = float(cfg["x0"])
        h_step = 0.002
        x, v, p = 0.0, 0.0, 0.0
        max_rel_res = 0.0
        diverged = False
        diverge_step = 0
        for step_idx in range(1, 500):
            V = A_p * (x + x0)
            if V <= 0.0 or not math.isfinite(p) or abs(p) > 1e12:
                diverged = True
                diverge_step = step_idx
                break
            Q = orifice_flow_turbulent(p_s - p, C_d, A_o, rho0)
            dp_dt = (beta / V) * (Q - A_p * v)
            dv_dt = (A_p * p - F) / m
            p1 = p + h_step * dp_dt
            v1 = v + h_step * dv_dt
            x1 = x + h_step * v
            V1 = A_p * (x1 + x0)
            if not (math.isfinite(p1) and math.isfinite(v1) and V1 > 0.0):
                diverged = True
                diverge_step = step_idx
                break
            E_in = p_s * Q * h_step
            E_mech = F * v * h_step
            E_orifice = (p_s - p) * Q * h_step
            dE = 0.5 * m * (v1 * v1 - v * v) + (V1 * p1 * p1 - V * p * p) / (2.0 * beta)
            res = abs(E_in - E_mech - E_orifice - dE)
            rel = res / max(abs(E_in), 1e-12)
            if rel > max_rel_res:
                max_rel_res = rel
            if abs(p1) > 1e10:
                diverged = True
                diverge_step = step_idx
                break
            x, v, p = x1, v1, p1
        caught = diverged or max_rel_res > PER_STEP_RESIDUAL_TOL
        return caught, {
            "plant": plant,
            "diverged": diverged,
            "diverge_step": diverge_step,
            "max_rel_residual": float(f"{max_rel_res:.6e}"),
            "caught": caught,
        }

    if plant == "reverse-sign":
        # Reverse-flow transient: start chamber pressurized ABOVE supply (p_init = 15 MPa > 10 MPa)
        # so flow reverses (dM < 0) and wrong-sign orifice dissipation yields negative orifice heat!
        res = run_variable_volume_phs(
            cfg,
            Fraction(1, 5000),
            duration_s=0.02,
            mode="reverse-sign",
            p_init=15.0e6,
            v_init=0.0,
        )
        caught = res["min_orifice_heat_j"] < -1e-6 or not res["balance_closes"]
        return caught, {
            "plant": plant,
            "p_init_mpa": 15.0,
            "p_supply_mpa": 10.0,
            "min_orifice_heat_j": res["min_orifice_heat_j"],
            "accum_rel_residual": res["accum_rel_residual"],
            "caught": caught,
        }

    if plant == "supply-pressure-loss":
        res = run_variable_volume_phs(
            cfg,
            Fraction(1, 500),
            duration_s=1.0,
            mode="supply-pressure-loss",
        )
        caught = res["max_rel_step_residual_settled"] > PER_STEP_RESIDUAL_TOL or res["accum_rel_residual"] > ACCUM_RESIDUAL_TOL
        return caught, {
            "plant": plant,
            "max_rel_step_residual_settled": res["max_rel_step_residual_settled"],
            "accum_rel_residual": res["accum_rel_residual"],
            "total_E_mech_j": res["total_E_mech_j"],
            "total_residual_j": res["total_residual_j"],
            "caught": caught,
        }

    if plant == "laminar-orifice":
        res = run_variable_volume_phs(
            cfg,
            Fraction(1, 500),
            duration_s=1.0,
            mode="laminar-orifice",
        )
        caught = not res["speed_within_0p5pct"]
        return caught, {
            "plant": plant,
            "settled_v_m_s": res["final_v_m_s"],
            "closed_form_v_m_s": res["closed_form_v_m_s"],
            "speed_rel_err": res["speed_rel_err"],
            "caught": caught,
        }

    raise ValueError(f"Unknown plant: {plant}")


def run_pilot() -> dict[str, Any]:
    hand = {k: hand_values(v) for k, v in PARAM_SETS.items()}

    runs = {
        "set1_h2ms": run_variable_volume_phs(PARAM_SETS["set1"], Fraction(1, 500), DURATION_S, "exact"),
        "set1_h0p2ms": run_variable_volume_phs(PARAM_SETS["set1"], Fraction(1, 5000), DURATION_S, "exact"),
        "set2_h0p1ms": run_variable_volume_phs(PARAM_SETS["set2_nominal"], Fraction(1, 10000), DURATION_S, "exact"),
        "set2_double_load_h0p1ms": run_variable_volume_phs(
            PARAM_SETS["set2_double_load"], Fraction(1, 10000), DURATION_S, "exact"
        ),
    }

    fixed_compliance_ref = {
        "set1_h2ms": run_fixed_compliance_phs(PARAM_SETS["set1"], Fraction(1, 500), DURATION_S),
        "set2_h0p1ms": run_fixed_compliance_phs(PARAM_SETS["set2_nominal"], Fraction(1, 10000), DURATION_S),
    }

    naive_varv_diagnostic = run_variable_volume_phs(
        PARAM_SETS["set1"], Fraction(1, 500), DURATION_S, "naive-varv-balance"
    )

    controls = {}
    for plant in ("explicit-pressure", "reverse-sign", "supply-pressure-loss", "laminar-orifice"):
        caught, payload = run_plant(plant)
        controls[plant] = payload

    all_balance_close = all(r["balance_closes"] for r in runs.values())
    all_speeds_pass = all(r["speed_within_0p5pct"] for r in runs.values())
    all_controls_caught = all(c["caught"] for c in controls.values())
    max_step_res = max(r["max_rel_step_residual_settled"] for r in runs.values())
    max_accum_res = max(r["accum_rel_residual"] for r in runs.values())
    max_speed_err = max(r["speed_rel_err"] for r in runs.values())

    verdict = "falsifier-rejected" if (all_balance_close and all_speeds_pass) else "falsifier-holds"

    return {
        "pilot": "PILOT-SINEW-02",
        "bead": "N15b-21",
        "work_package": "N15b-20",
        "ka": "KA-336",
        "kill_gate": "to-register",
        "tolerances": {
            "per_step_rel_settled": PER_STEP_RESIDUAL_TOL,
            "accum_rel_throughput": ACCUM_RESIDUAL_TOL,
            "speed_rel": SPEED_REL_TOL,
            "transient_end_s": TRANSIENT_END_S,
            "duration_s": DURATION_S,
        },
        "hand_values": hand,
        "runs": runs,
        "fixed_compliance_reference": fixed_compliance_ref,
        "naive_varv_diagnostic": {
            "note": "Pairing variable V(x) = A_p*(x + x0) with fixed-density p_s*Q omits advected elastic-energy flux (p^2/(2*beta))*Q (~1.20 W in Set 1)",
            "max_rel_step_residual_settled": naive_varv_diagnostic["max_rel_step_residual_settled"],
            "accum_rel_residual": naive_varv_diagnostic["accum_rel_residual"],
            "total_residual_j": naive_varv_diagnostic["total_residual_j"],
        },
        "negative_controls": controls,
        "summary": {
            "verdict": verdict,
            "all_balance_close": all_balance_close,
            "all_speeds_within_0p5pct": all_speeds_pass,
            "all_negative_controls_caught": all_controls_caught,
            "max_rel_step_residual_settled": float(f"{max_step_res:.6e}"),
            "max_accum_rel_residual": float(f"{max_accum_res:.6e}"),
            "max_speed_rel_err": float(f"{max_speed_err:.6e}"),
            "ka_336_tolerance_set": "rel 0.005 (speed); per-step 1e-9 settled; accum 1e-6 throughput",
            "funding_still_blocked_by": "consumer precondition and kill_gate=to-register on epic N15b-20",
        },
    }


def main(argv: list[str]) -> int:
    parser = argparse.ArgumentParser(description="N15b-21 hydraulic cylinder orifice pilot (PILOT-SINEW-02)")
    parser.add_argument(
        "--plant",
        choices=["explicit-pressure", "reverse-sign", "supply-pressure-loss", "laminar-orifice"],
        default=None,
    )
    parser.add_argument("--out", type=pathlib.Path, default=None)
    args = parser.parse_args(argv)

    if args.plant is not None:
        caught, payload = run_plant(args.plant)
        print(json.dumps(payload, sort_keys=True))
        if caught:
            print(f"PLANT CAUGHT {args.plant}: {json.dumps(payload, sort_keys=True)}", file=sys.stderr)
            return 1
        return 0

    report = run_pilot()
    payload = json.dumps(report, indent=2, sort_keys=True) + "\n"
    if args.out is not None:
        args.out.parent.mkdir(parents=True, exist_ok=True)
        args.out.write_text(payload, encoding="utf-8")
    else:
        sys.stdout.write(payload)
    return 0


if __name__ == "__main__":
    raise SystemExit(main(sys.argv[1:]))
