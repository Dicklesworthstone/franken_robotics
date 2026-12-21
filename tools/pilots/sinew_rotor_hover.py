#!/usr/bin/env python3
"""Paper-scale rotor-port hover and axial-climb energy-ledger pilot for N15b-22 (PILOT-SINEW-03, KA-334).

Pure standard-library Python, determinism class D0.
Models a 2.0 kg body held in 1D vertical hover by four identical rotors with axial momentum theory
and a 0.2 m altitude step at t = 2 s over a 10 s rollout at h = 2 ms (5,000 steps).

Evaluates:
  - Hand hover values (Omega, v_i, P_i, P_shaft = P_i/FM, Q_aero, rotor KE)
  - Axial-flow stepped model with exact step-average discrete ledger
  - Negative control 1 (`hover-only-inflow`): hover-only power formula during climb (~ -3.924 J residual)
  - Negative control 2 (`no-air-port`): air-port export omitted (~ +2,237 J deficit)
"""

from __future__ import annotations

import argparse
import json
import math
import pathlib
import sys
from fractions import Fraction
from typing import Any

MASS_KG = 2.0
GRAVITY_M_S2 = 9.81
N_ROTORS = 4
ROTOR_RADIUS_M = 0.10
DISC_AREA_M2 = math.pi * ROTOR_RADIUS_M * ROTOR_RADIUS_M
AIR_DENSITY_KG_M3 = 1.225
C_T = 0.012
FIGURE_OF_MERIT = 0.70
J_ROTOR_KG_M2 = 2.0e-5

OMEGA_N = 4.0
ZETA = 1.0
K_P = MASS_KG * OMEGA_N * OMEGA_N  # 32.0 N/m
K_D = 2.0 * ZETA * OMEGA_N * MASS_KG  # 16.0 N*s/m
K_OMEGA = 200.0  # s^-1

H_FRAC = Fraction(1, 500)  # 2 ms
DURATION_S = 10.0
STEP_TIME_S = 2.0
ALTITUDE_STEP_M = 0.2
SETTLED_START_S = 8.0

THRUST_REL_TOL = 1e-6
POWER_REL_TOL = 1e-5
LEDGER_REL_TOL = 1e-6


def hand_hover_values() -> dict[str, float]:
    """Closed-form hover values for the 2 kg four-rotor fixture."""
    weight = MASS_KG * GRAVITY_M_S2
    T_rotor = weight / float(N_ROTORS)
    omega_r_sq = T_rotor / (C_T * AIR_DENSITY_KG_M3 * DISC_AREA_M2)
    omega_r = math.sqrt(omega_r_sq)
    omega = omega_r / ROTOR_RADIUS_M
    v_i = math.sqrt(T_rotor / (2.0 * AIR_DENSITY_KG_M3 * DISC_AREA_M2))
    P_i_rotor = T_rotor * v_i
    P_i_total = float(N_ROTORS) * P_i_rotor
    P_shaft_rotor = P_i_rotor / FIGURE_OF_MERIT
    P_shaft_total = float(N_ROTORS) * P_shaft_rotor
    P_profile_rotor = P_shaft_rotor - P_i_rotor
    Q_aero_rotor = P_shaft_rotor / omega
    ke_rotor = 0.5 * J_ROTOR_KG_M2 * omega * omega
    return {
        "weight_n": weight,
        "disc_area_m2": DISC_AREA_M2,
        "thrust_per_rotor_n": T_rotor,
        "omega_rad_s": omega,
        "tip_speed_m_s": omega_r,
        "v_i_m_s": v_i,
        "P_i_per_rotor_w": P_i_rotor,
        "P_i_total_w": P_i_total,
        "P_shaft_per_rotor_w": P_shaft_rotor,
        "P_shaft_total_w": P_shaft_total,
        "P_profile_per_rotor_w": P_profile_rotor,
        "Q_aero_per_rotor_nm": Q_aero_rotor,
        "rotor_ke_per_rotor_j": ke_rotor,
    }


def run_rollout(mode: str = "axial-flow") -> dict[str, Any]:
    """Step the 10 s hover + 0.2 m altitude step rollout at h = 2 ms.

    Modes:
      - "axial-flow": full axial momentum theory v_i*(v_i + v_c) = T/(2*rho*A) with air port
      - "hover-only-inflow": negative control booking hover-only power P_i/FM without climb work
      - "no-air-port": negative control omitting the air-port export line from the ledger
    """
    hv = hand_hover_values()
    h = float(H_FRAC)
    n_steps = int(Fraction(str(DURATION_S)) / H_FRAC)
    weight = hv["weight_n"]
    v_i_hover = hv["v_i_m_s"]
    k_thrust = C_T * AIR_DENSITY_KG_M3 * DISC_AREA_M2 * ROTOR_RADIUS_M * ROTOR_RADIUS_M
    denom_2rhoA = 2.0 * AIR_DENSITY_KG_M3 * DISC_AREA_M2

    z = 0.0
    v = 0.0
    omega = hv["omega_rad_s"]
    z0, v0, omega0 = z, v, omega

    sum_shaft_j = 0.0
    sum_body_thrust_work_j = 0.0
    sum_air_export_j = 0.0
    sum_rotor_dke_j = 0.0
    sum_residual_j = 0.0
    sum_body_residual_j = 0.0

    max_step_residual_rel = 0.0
    worst_step: dict[str, Any] | None = None

    max_settled_thrust_rel = 0.0
    max_settled_pi_rel = 0.0
    max_settled_pshaft_rel = 0.0
    final_thrust_n = 0.0
    final_pi_total_w = 0.0
    final_pshaft_total_w = 0.0

    for step_idx in range(1, n_steps + 1):
        t_start = (step_idx - 1) * h
        t_end = step_idx * h
        z_ref = ALTITUDE_STEP_M if t_start >= STEP_TIME_S - 1e-12 else 0.0

        # Altitude PD loop
        T_cmd = max(0.0, weight + K_P * (z_ref - z) - K_D * v)
        omega_cmd = math.sqrt(T_cmd / (float(N_ROTORS) * k_thrust))

        # Thrust at start of step & exact trapezoidal vertical body integration
        T_rotor = k_thrust * omega * omega
        T_total = float(N_ROTORS) * T_rotor
        a_z = (T_total - weight) / MASS_KG
        v_next = v + a_z * h
        v_bar = 0.5 * (v + v_next)
        dz = v_bar * h
        z_next = z + dz

        # Guard against vortex-ring descent (v_c < -0.5 * v_i_hover)
        if v_bar < -0.5 * v_i_hover:
            raise ValueError(f"Vortex-ring descent refused at step {step_idx}: v_bar={v_bar:.4f} m/s")

        # Rotor speed loop update (exact step-average Omega_bar)
        omega_next = omega + K_OMEGA * (omega_cmd - omega) * h
        omega_bar = 0.5 * (omega + omega_next)

        # Hover-reference induced velocity and profile power per rotor
        v_i_h = math.sqrt(T_rotor / denom_2rhoA) if T_rotor > 0.0 else 0.0
        P_prof_rotor = (1.0 / FIGURE_OF_MERIT - 1.0) * T_rotor * v_i_h

        # Axial momentum theory induced velocity: v_i * (v_i + v_bar) = T_rotor / (2 * rho * A)
        v_i_axial = -0.5 * v_bar + math.sqrt(0.25 * v_bar * v_bar + T_rotor / denom_2rhoA)

        if mode == "hover-only-inflow":
            # Planted defect: rotor shaft reaction torque uses hover-only power (omits T * v_bar climb work)
            P_aero_rotor = T_rotor * v_i_h + P_prof_rotor
            E_air_rotor = (T_rotor * v_i_h + P_prof_rotor) * h
        elif mode == "no-air-port":
            # Planted defect: exact axial aerodynamics, but air-port line omitted from ledger
            P_aero_rotor = T_rotor * v_bar + T_rotor * v_i_axial + P_prof_rotor
            E_air_rotor = 0.0
        else:
            P_aero_rotor = T_rotor * v_bar + T_rotor * v_i_axial + P_prof_rotor
            E_air_rotor = (T_rotor * v_i_axial + P_prof_rotor) * h

        Q_aero = P_aero_rotor / omega_bar
        tau = Q_aero + J_ROTOR_KG_M2 * K_OMEGA * (omega_cmd - omega)

        # Four-rotor step energy ledger using exact step-average quantities
        W_shaft = float(N_ROTORS) * tau * omega_bar * h
        W_body_thrust = float(N_ROTORS) * T_rotor * dz
        E_air = float(N_ROTORS) * E_air_rotor
        dE_rotor = float(N_ROTORS) * 0.5 * J_ROTOR_KG_M2 * (omega_next - omega) * (omega_next + omega)
        res_step = W_shaft - W_body_thrust - E_air - dE_rotor

        # Independent body mechanical energy balance: thrust work - weight*dz == dKE_body
        dE_body = 0.5 * MASS_KG * (v_next - v) * (v_next + v) + weight * dz
        body_res = W_body_thrust - dE_body

        rel_step = abs(res_step) / max(abs(W_shaft), 1e-12)
        if rel_step > max_step_residual_rel:
            max_step_residual_rel = rel_step
            worst_step = {
                "step": step_idx,
                "t_s": round(t_end, 6),
                "W_shaft_j": W_shaft,
                "W_body_thrust_j": W_body_thrust,
                "E_air_j": E_air,
                "dE_rotor_j": dE_rotor,
                "residual_j": res_step,
                "rel_residual": rel_step,
            }

        sum_shaft_j += W_shaft
        sum_body_thrust_work_j += W_body_thrust
        sum_air_export_j += E_air
        sum_rotor_dke_j += dE_rotor
        sum_residual_j += res_step
        sum_body_residual_j += body_res

        P_i_step_total = float(N_ROTORS) * T_rotor * v_i_axial
        P_shaft_step_total = float(N_ROTORS) * tau * omega_bar
        if t_end >= SETTLED_START_S - 1e-12:
            thr_rel = abs(T_total - weight) / weight
            pi_rel = abs(P_i_step_total - hv["P_i_total_w"]) / hv["P_i_total_w"]
            ps_rel = abs(P_shaft_step_total - hv["P_shaft_total_w"]) / hv["P_shaft_total_w"]
            if thr_rel > max_settled_thrust_rel:
                max_settled_thrust_rel = thr_rel
            if pi_rel > max_settled_pi_rel:
                max_settled_pi_rel = pi_rel
            if ps_rel > max_settled_pshaft_rel:
                max_settled_pshaft_rel = ps_rel
            final_thrust_n = T_total
            final_pi_total_w = P_i_step_total
            final_pshaft_total_w = P_shaft_step_total

        z, v, omega = z_next, v_next, omega_next

    accum_rel = abs(sum_residual_j) / max(abs(sum_shaft_j), 1e-12)
    body_dE_total = (0.5 * MASS_KG * (v * v - v0 * v0)) + weight * (z - z0)
    rotor_dE_total = float(N_ROTORS) * 0.5 * J_ROTOR_KG_M2 * (omega * omega - omega0 * omega0)

    return {
        "mode": mode,
        "h_s": h,
        "h_rational": f"{H_FRAC.numerator}/{H_FRAC.denominator}",
        "n_steps": n_steps,
        "duration_s": DURATION_S,
        "final_z_m": round(z, 12),
        "final_v_m_s": float(f"{v:.6e}"),
        "final_omega_rad_s": round(omega, 9),
        "final_thrust_total_n": round(final_thrust_n, 10),
        "final_P_i_total_w": round(final_pi_total_w, 9),
        "final_P_shaft_total_w": round(final_pshaft_total_w, 9),
        "max_settled_thrust_rel_err": float(f"{max_settled_thrust_rel:.6e}"),
        "max_settled_P_i_rel_err": float(f"{max_settled_pi_rel:.6e}"),
        "max_settled_P_shaft_rel_err": float(f"{max_settled_pshaft_rel:.6e}"),
        "settled_thrust_passes": max_settled_thrust_rel <= THRUST_REL_TOL,
        "settled_power_passes": max_settled_pi_rel <= POWER_REL_TOL and max_settled_pshaft_rel <= POWER_REL_TOL,
        "total_shaft_energy_j": round(sum_shaft_j, 8),
        "total_body_thrust_work_j": round(sum_body_thrust_work_j, 8),
        "total_body_energy_change_j": round(body_dE_total, 8),
        "total_air_export_j": round(sum_air_export_j, 8),
        "total_rotor_dke_j": float(f"{sum_rotor_dke_j:.6e}"),
        "total_rotor_dke_exact_j": float(f"{rotor_dE_total:.6e}"),
        "accum_residual_j": float(f"{sum_residual_j:.6e}"),
        "accum_residual_rel": float(f"{accum_rel:.6e}"),
        "body_balance_residual_j": float(f"{sum_body_residual_j:.6e}"),
        "max_step_residual_rel": float(f"{max_step_residual_rel:.6e}"),
        "ledger_closes": accum_rel <= LEDGER_REL_TOL,
        "worst_step": worst_step,
    }


def run_plant(plant: str) -> tuple[bool, dict[str, Any]]:
    if plant not in ("hover-only-inflow", "no-air-port"):
        raise ValueError(f"Unknown plant: {plant}")
    res = run_rollout(mode=plant)
    caught = not res["ledger_closes"]
    payload = {
        "plant": plant,
        "accum_residual_j": res["accum_residual_j"],
        "accum_residual_rel": res["accum_residual_rel"],
        "total_shaft_energy_j": res["total_shaft_energy_j"],
        "total_air_export_j": res["total_air_export_j"],
        "caught": caught,
    }
    return caught, payload


def run_pilot() -> dict[str, Any]:
    hv = hand_hover_values()
    axial = run_rollout("axial-flow")
    hover_only = run_rollout("hover-only-inflow")
    no_air = run_rollout("no-air-port")

    controls = {
        "hover-only-inflow": {
            "plant": "hover-only-inflow",
            "accum_residual_j": hover_only["accum_residual_j"],
            "accum_residual_rel": hover_only["accum_residual_rel"],
            "expected_climb_work_j": round(-MASS_KG * GRAVITY_M_S2 * ALTITUDE_STEP_M, 6),
            "caught": not hover_only["ledger_closes"],
        },
        "no-air-port": {
            "plant": "no-air-port",
            "accum_residual_j": no_air["accum_residual_j"],
            "accum_residual_rel": no_air["accum_residual_rel"],
            "total_shaft_energy_j": no_air["total_shaft_energy_j"],
            "caught": not no_air["ledger_closes"],
        },
    }

    passes_all = (
        axial["ledger_closes"]
        and axial["settled_thrust_passes"]
        and axial["settled_power_passes"]
    )
    verdict = "falsifier-rejected" if passes_all else "falsifier-holds"

    return {
        "pilot": "PILOT-SINEW-03",
        "bead": "N15b-22",
        "work_package": "BD-419",
        "ka": "KA-334",
        "kill_gate": "KILL-SINEW-ROTOR",
        "tolerances": {
            "settled_thrust_rel": THRUST_REL_TOL,
            "settled_power_rel": POWER_REL_TOL,
            "accum_ledger_rel_shaft": LEDGER_REL_TOL,
        },
        "hand_values": hv,
        "axial_flow_run": axial,
        "hover_only_control_run": hover_only,
        "no_air_port_control_run": no_air,
        "negative_controls": controls,
        "summary": {
            "verdict": verdict,
            "axial_ledger_closes": axial["ledger_closes"],
            "settled_thrust_within_1e6": axial["settled_thrust_passes"],
            "settled_power_within_1e5": axial["settled_power_passes"],
            "both_negative_controls_caught": all(c["caught"] for c in controls.values()),
            "axial_accum_residual_j": axial["accum_residual_j"],
            "axial_accum_residual_rel": axial["accum_residual_rel"],
            "hover_only_residual_j": hover_only["accum_residual_j"],
            "hover_only_residual_rel": hover_only["accum_residual_rel"],
            "no_air_port_residual_j": no_air["accum_residual_j"],
            "no_air_port_residual_rel": no_air["accum_residual_rel"],
            "consumer_clause_note": "Pilot survival does not establish a consumer; KILL-SINEW-ROTOR consumer clause is decided in N15b-23.",
        },
    }


def main(argv: list[str]) -> int:
    parser = argparse.ArgumentParser(description="N15b-22 rotor-port hover pilot (PILOT-SINEW-03)")
    parser.add_argument("--plant", choices=["hover-only-inflow", "no-air-port"], default=None)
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
