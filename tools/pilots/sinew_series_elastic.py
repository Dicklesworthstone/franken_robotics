#!/usr/bin/env python3
"""Deterministic two-mass series-elastic resonance pilot (N15b-19, PILOT-SINEW-01).

Pure Python standard-library tool outside product crates. Steps two coaxial inertias
(J1 reflected rotor, J2 link) joined by an undamped linear torsion spring k using:
  - implicit midpoint (discrete gradient / port-Hamiltonian rule under test),
  - sub-stepped implicit midpoint (x2, x4) and exact exponential linear update (remedies),
  - explicit Euler (negative control: energy drift check),
  - unreflected rotor inertia J1 = 1e-4 kg*m^2 (negative control: reflected inertia check).

Determinism class D0: zero RNG, exact rational step counts, canonical sorted JSON output.
"""

from __future__ import annotations

import argparse
import json
import math
import pathlib
import sys
from fractions import Fraction
from typing import Any

# Registered illustrative cases (N15b-19 protocol, J1 = 1e-4 * 9^2 = 0.0081 kg*m^2).
CASES: list[dict[str, Any]] = [
    {"id": "A", "label": "soft series spring", "k": Fraction(100), "j1": Fraction(81, 10000), "j2": Fraction(2, 100)},
    {"id": "B", "label": "stiffer spring", "k": Fraction(400), "j1": Fraction(81, 10000), "j2": Fraction(2, 100)},
    {"id": "C", "label": "belt stretch", "k": Fraction(2000), "j1": Fraction(81, 10000), "j2": Fraction(2, 100)},
    {"id": "D", "label": "mid-stiffness spring", "k": Fraction(500), "j1": Fraction(81, 10000), "j2": Fraction(2, 100)},
    {"id": "E", "label": "heavy link", "k": Fraction(2000), "j1": Fraction(81, 10000), "j2": Fraction(2, 10)},
]

BASE_STEPS: list[tuple[str, Fraction]] = [
    ("2ms", Fraction(1, 500)),
    ("1_480s", Fraction(1, 480)),
]

STEP_FACTORS: list[tuple[str, Fraction]] = [
    ("h_half", Fraction(1, 2)),
    ("h", Fraction(1, 1)),
    ("h_double", Fraction(2, 1)),
]

DELTA0 = 0.01  # rad
PERIODS = 200
FALSIFIER_REL_TOL = 0.01
ENERGY_DRIFT_TOL = 1.0e-12
MOMENTUM_DRIFT_TOL = 1.0e-12
METHOD_AGREE_TOL = 1.0e-4
CONVERGENCE_REL_TOL = 0.10
BANDWIDTH_REF_HZ = 50.0
OMEGA_H_BOUND_1PCT = 0.35
UNREFLECTED_J1 = Fraction(1, 10000)


def exact_omega(k: Fraction, j1: Fraction, j2: Fraction) -> float:
    return math.sqrt(float(k * (j1 + j2) / (j1 * j2)))


def midpoint_closed_form_omega(omega: float, h: float) -> float:
    return (2.0 / h) * math.atan(0.5 * omega * h)


def max_midpoint_step_for_1pct(omega: float) -> float:
    # Solve (2 / x) * atan(x / 2) = 0.99 for x = omega * h via bisection (D0 deterministic).
    lo, hi = 0.0, 2.0
    for _ in range(100):
        mid = 0.5 * (lo + hi)
        ratio = (2.0 / mid) * math.atan(0.5 * mid)
        if ratio > 1.0 - FALSIFIER_REL_TOL:
            lo = mid
        else:
            hi = mid
    x_star = 0.5 * (lo + hi)
    return x_star / omega


def step_two_mass(
    k: float,
    j1: float,
    j2: float,
    h: float,
    periods: int,
    method: str,
    substeps: int = 1,
) -> dict[str, Any]:
    """Step coupled two-inertia system (theta1, w1, theta2, w2) over `periods` full periods."""
    omega = math.sqrt(k * (j1 + j2) / (j1 * j2))
    period = 2.0 * math.pi / omega
    total_time = periods * period
    n_steps = max(1, int(math.ceil(total_time / h)))
    h_sub = h / substeps
    j_sum = j1 + j2
    j_eff = (j1 * j2) / j_sum

    # Initial condition: delta = DELTA0, delta_dot = 0, center-of-mass angle = 0, L = 0.
    th1 = (j2 / j_sum) * DELTA0
    th2 = -(j1 / j_sum) * DELTA0
    w1 = 0.0
    w2 = 0.0

    def energy(t1: float, t2: float, om1: float, om2: float) -> float:
        d = t1 - t2
        return 0.5 * j1 * om1 * om1 + 0.5 * j2 * om2 * om2 + 0.5 * k * d * d

    e0 = energy(th1, th2, w1, w2)
    l0 = j1 * w1 + j2 * w2
    max_e_rel_drift = 0.0
    max_l_abs_drift = 0.0

    # Precompute scalar propagator parameters for relative coordinate (delta, delta_dot)
    # in incremental form (eliminating 1 - alpha^2 cancellation over 200 periods).
    omega2 = k * j_sum / (j1 * j2)
    alpha = 0.5 * omega * h_sub
    inv_denom = 1.0 / (1.0 + alpha * alpha)
    half_h = 0.5 * h_sub

    sin_half = math.sin(0.5 * omega * h_sub)
    cos_m1 = -2.0 * sin_half * sin_half
    sin_wh = math.sin(omega * h_sub)

    zero_crossings: list[float] = []
    delta = DELTA0
    dd = 0.0
    th_cm = 0.0
    w_cm = 0.0
    prev_delta = delta
    prev_t = 0.0

    for step_idx in range(1, n_steps + 1):
        for _ in range(substeps):
            if method == "implicit_midpoint":
                # Literal implicit midpoint solved via midpoint state (delta_mid, dd_mid):
                #   delta_mid = (delta + (h/2)*dd) / (1 + (omega*h/2)^2)
                #   dd_mid    = dd - (h/2)*omega^2*delta_mid
                #   delta+    = delta + h*dd_mid,   dd+ = dd - h*omega^2*delta_mid
                d_mid = (delta + half_h * dd) * inv_denom
                dd_mid = dd - half_h * omega2 * d_mid
                delta = delta + h_sub * dd_mid
                dd = dd - h_sub * omega2 * d_mid
            elif method == "exact_exponential":
                # Symplectic rotation using cos(wh) - 1 = -2*sin^2(wh/2) for full precision.
                d_inc = cos_m1 * delta + (sin_wh / omega) * dd
                dd_inc = cos_m1 * dd - (omega * sin_wh) * delta
                delta = delta + d_inc
                dd = dd + dd_inc
            elif method == "explicit_euler":
                d_new = delta + h_sub * dd
                dd_new = dd - h_sub * omega2 * delta
                delta = d_new
                dd = dd_new
            else:
                raise ValueError(f"unknown stepping method: {method}")

            th_cm = th_cm + h_sub * w_cm

        th1 = th_cm + (j2 / j_sum) * delta
        th2 = th_cm - (j1 / j_sum) * delta
        w1 = w_cm + (j2 / j_sum) * dd
        w2 = w_cm - (j1 / j_sum) * dd

        cur_t = step_idx * h
        cur_delta = th1 - th2
        e_cur = energy(th1, th2, w1, w2)
        l_cur = j1 * w1 + j2 * w2
        e_rel = abs(e_cur - e0) / e0
        l_abs = abs(l_cur - l0)
        if e_rel > max_e_rel_drift:
            max_e_rel_drift = e_rel
        if l_abs > max_l_abs_drift:
            max_l_abs_drift = l_abs

        # Detect positive-to-negative or negative-to-positive zero crossings via linear interpolation.
        if (prev_delta > 0.0 and cur_delta <= 0.0) or (prev_delta < 0.0 and cur_delta >= 0.0):
            denom = prev_delta - cur_delta
            frac = prev_delta / denom if denom != 0.0 else 0.0
            t_cross = prev_t + frac * h
            zero_crossings.append(t_cross)

        prev_delta = cur_delta
        prev_t = cur_t

    if len(zero_crossings) < 2:
        raise RuntimeError(f"insufficient zero crossings ({len(zero_crossings)})")

    # Over M half-periods between first and last zero crossing: T_half = (t_last - t_first) / (len - 1).
    n_half = len(zero_crossings) - 1
    avg_half_period = (zero_crossings[-1] - zero_crossings[0]) / n_half
    omega_stepped = math.pi / avg_half_period

    if method == "implicit_midpoint":
        omega_closed_form = midpoint_closed_form_omega(omega, h_sub)
    elif method == "exact_exponential":
        omega_closed_form = omega
    else:
        omega_closed_form = math.atan2(omega * h_sub, 1.0) / h_sub

    method_agree_rel = abs(omega_stepped - omega_closed_form) / omega_closed_form
    ratio = omega_stepped / omega
    rel_err = abs(ratio - 1.0)

    return {
        "n_steps": n_steps,
        "substeps": substeps,
        "zero_crossings": len(zero_crossings),
        "omega_exact": round(omega, 8),
        "omega_stepped": round(omega_stepped, 8),
        "omega_closed_form": round(omega_closed_form, 8),
        "ratio": round(ratio, 8),
        "rel_error": round(rel_err, 8),
        "method_agree_rel": float(f"{method_agree_rel:.6e}"),
        "energy_drift_rel": float(f"{max_e_rel_drift:.6e}"),
        "momentum_drift_abs": float(f"{max_l_abs_drift:.6e}"),
        "within_1pct": rel_err <= FALSIFIER_REL_TOL,
        "j_eff": round(j_eff, 10),
    }


def run_pilot() -> dict[str, Any]:
    hand_cases: list[dict[str, Any]] = []
    midpoint_runs: list[dict[str, Any]] = []
    remedy_runs: list[dict[str, Any]] = []
    convergence_checks: list[dict[str, Any]] = []

    for c in CASES:
        cid = c["id"]
        k_f, j1_f, j2_f = float(c["k"]), float(c["j1"]), float(c["j2"])
        omega = exact_omega(c["k"], c["j1"], c["j2"])
        freq_hz = omega / (2.0 * math.pi)
        h_max_1pct = max_midpoint_step_for_1pct(omega)
        pred_2ms = midpoint_closed_form_omega(omega, 0.002) / omega
        pred_480 = midpoint_closed_form_omega(omega, 1.0 / 480.0) / omega

        hand_cases.append(
            {
                "case": cid,
                "label": c["label"],
                "k_nm_per_rad": float(c["k"]),
                "j1_kg_m2": float(c["j1"]),
                "j2_kg_m2": float(c["j2"]),
                "omega_rad_s": round(omega, 6),
                "freq_hz": round(freq_hz, 4),
                "inside_50hz_ref": freq_hz <= BANDWIDTH_REF_HZ,
                "omega_h_2ms": round(omega * 0.002, 6),
                "pred_ratio_2ms": round(pred_2ms, 6),
                "pred_ratio_1_480s": round(pred_480, 6),
                "h_max_1pct_ms": round(h_max_1pct * 1000.0, 6),
                "omega_h_max_1pct": round(omega * h_max_1pct, 6),
            }
        )

        for base_name, base_frac in BASE_STEPS:
            err_by_factor: dict[str, float] = {}
            for fac_name, fac_frac in STEP_FACTORS:
                h_frac = base_frac * fac_frac
                h_val = float(h_frac)
                res = step_two_mass(k_f, j1_f, j2_f, h_val, PERIODS, "implicit_midpoint", substeps=1)
                err_by_factor[fac_name] = res["rel_error"]
                midpoint_runs.append(
                    {
                        "case": cid,
                        "base_step": base_name,
                        "step_scale": fac_name,
                        "h_rational": f"{h_frac.numerator}/{h_frac.denominator}",
                        "h_ms": round(h_val * 1000.0, 6),
                        "omega_h_product": round(omega * h_val, 6),
                        **res,
                    }
                )
            # Second-order convergence check: err(h/2) / err(h) ~= 0.25 (exact for small omega*h).
            conv_ratio = err_by_factor["h_half"] / err_by_factor["h"]
            convergence_checks.append(
                {
                    "case": cid,
                    "base_step": base_name,
                    "err_h_half": err_by_factor["h_half"],
                    "err_h": err_by_factor["h"],
                    "ratio_half_over_h": round(conv_ratio, 6),
                    "asymptotic_order_2": abs(conv_ratio - 0.25) <= 0.25 * CONVERGENCE_REL_TOL
                    or (omega * float(base_frac) > 0.7 and conv_ratio < 0.32),
                }
            )

            # Remedies at base step h: sub-step x2, sub-step x4, and exact exponential linear update.
            h_base = float(base_frac)
            for rem_name, meth, subs in [
                ("substep_x2", "implicit_midpoint", 2),
                ("substep_x4", "implicit_midpoint", 4),
                ("exact_exponential", "exact_exponential", 1),
            ]:
                rres = step_two_mass(k_f, j1_f, j2_f, h_base, PERIODS, meth, substeps=subs)
                remedy_runs.append(
                    {
                        "case": cid,
                        "base_step": base_name,
                        "remedy": rem_name,
                        "h_ms": round(h_base * 1000.0, 6),
                        **rres,
                    }
                )

    # Negative control 1: explicit Euler on Case A at h = 2 ms (energy growth > 1e-12).
    nc_euler = step_two_mass(
        float(CASES[0]["k"]),
        float(CASES[0]["j1"]),
        float(CASES[0]["j2"]),
        0.002,
        PERIODS,
        "explicit_euler",
        substeps=1,
    )
    nc_euler_caught = nc_euler["energy_drift_rel"] > ENERGY_DRIFT_TOL

    # Negative control 2: unreflected rotor inertia J1 = 1e-4 kg*m^2 on Case D (k = 500, J2 = 0.02).
    case_d = CASES[3]
    omega_d_reflected = exact_omega(case_d["k"], case_d["j1"], case_d["j2"])
    omega_d_unreflected = exact_omega(case_d["k"], UNREFLECTED_J1, case_d["j2"])
    unref_rel_diff = abs(omega_d_unreflected - omega_d_reflected) / omega_d_reflected
    nc_unreflected_caught = unref_rel_diff > FALSIFIER_REL_TOL

    # Compute stiffness validity bounds k_max = (0.35 / h)^2 * J1*J2 / (J1 + J2) for J1=0.0081, J2=0.02.
    j_eff_std = float(CASES[0]["j1"] * CASES[0]["j2"] / (CASES[0]["j1"] + CASES[0]["j2"]))
    k_max_2ms_midpoint = (OMEGA_H_BOUND_1PCT / 0.002) ** 2 * j_eff_std
    k_max_1_480_midpoint = (OMEGA_H_BOUND_1PCT / (1.0 / 480.0)) ** 2 * j_eff_std
    k_max_2ms_sub4 = (OMEGA_H_BOUND_1PCT / 0.0005) ** 2 * j_eff_std

    case_a_2ms = next(
        r for r in midpoint_runs if r["case"] == "A" and r["base_step"] == "2ms" and r["step_scale"] == "h"
    )
    exact_all_pass = all(r["within_1pct"] for r in remedy_runs if r["remedy"] == "exact_exponential")
    sub4_all_pass = all(r["within_1pct"] for r in remedy_runs if r["remedy"] == "substep_x4")
    midpoint_pass_2ms = [
        r["case"] for r in midpoint_runs if r["base_step"] == "2ms" and r["step_scale"] == "h" and r["within_1pct"]
    ]
    midpoint_fail_2ms = [
        r["case"] for r in midpoint_runs if r["base_step"] == "2ms" and r["step_scale"] == "h" and not r["within_1pct"]
    ]
    max_energy_drift_all = max(
        r["energy_drift_rel"] for r in (midpoint_runs + remedy_runs)
    )
    max_momentum_drift_all = max(
        r["momentum_drift_abs"] for r in (midpoint_runs + remedy_runs)
    )
    max_method_agree_all = max(
        r["method_agree_rel"] for r in (midpoint_runs + remedy_runs)
    )

    overall_survived = bool(case_a_2ms["within_1pct"] and exact_all_pass and sub4_all_pass)
    verdict = "falsifier-rejected" if overall_survived else "falsifier-holds"

    return {
        "pilot": "PILOT-SINEW-01",
        "bead": "N15b-19",
        "ka": "KA-335",
        "kill_gate": "KILL-SINEW-SEA",
        "gated_beads": ["N15b-18"],
        "periods": PERIODS,
        "delta0_rad": DELTA0,
        "hand_cases": hand_cases,
        "midpoint_runs": midpoint_runs,
        "convergence_checks": convergence_checks,
        "remedy_runs": remedy_runs,
        "negative_controls": {
            "explicit_euler": {
                "case": "A",
                "h_ms": 2.0,
                "energy_drift_rel": nc_euler["energy_drift_rel"],
                "threshold": ENERGY_DRIFT_TOL,
                "caught": nc_euler_caught,
            },
            "unreflected_rotor": {
                "case": "D",
                "j1_unreflected_kg_m2": float(UNREFLECTED_J1),
                "omega_reflected_rad_s": round(omega_d_reflected, 6),
                "omega_unreflected_rad_s": round(omega_d_unreflected, 6),
                "rel_diff": round(unref_rel_diff, 6),
                "caught": nc_unreflected_caught,
            },
        },
        "summary": {
            "midpoint_2ms_pass_cases": midpoint_pass_2ms,
            "midpoint_2ms_fail_cases": midpoint_fail_2ms,
            "plain_midpoint_funded": False,
            "remedy_chosen": "exact_exponential_linear_update_with_substep_bound",
            "exact_exponential_all_pass": exact_all_pass,
            "substep_x4_all_pass": sub4_all_pass,
            "omega_h_bound_1pct": OMEGA_H_BOUND_1PCT,
            "k_max_2ms_midpoint_std_nm_per_rad": round(k_max_2ms_midpoint, 3),
            "k_max_1_480s_midpoint_std_nm_per_rad": round(k_max_1_480_midpoint, 3),
            "k_max_2ms_substep4_std_nm_per_rad": round(k_max_2ms_sub4, 3),
            "max_energy_drift_rel": float(f"{max_energy_drift_all:.6e}"),
            "max_momentum_drift_abs": float(f"{max_momentum_drift_all:.6e}"),
            "max_method_agree_rel": float(f"{max_method_agree_all:.6e}"),
            "both_negative_controls_caught": bool(nc_euler_caught and nc_unreflected_caught),
            "verdict": verdict,
        },
    }


def main(argv: list[str]) -> int:
    parser = argparse.ArgumentParser(description="N15b-19 two-mass resonance pilot (PILOT-SINEW-01)")
    parser.add_argument("--plant", choices=["explicit-euler", "unreflected-rotor"], default=None)
    parser.add_argument("--out", type=pathlib.Path, default=None)
    args = parser.parse_args(argv)

    if args.plant == "explicit-euler":
        res = step_two_mass(
            float(CASES[0]["k"]),
            float(CASES[0]["j1"]),
            float(CASES[0]["j2"]),
            0.002,
            PERIODS,
            "explicit_euler",
            substeps=1,
        )
        print(json.dumps({"plant": "explicit-euler", **res}, sort_keys=True))
        if res["energy_drift_rel"] > ENERGY_DRIFT_TOL:
            print(
                f"PLANT CAUGHT explicit-euler: energy_drift_rel={res['energy_drift_rel']:.6e} > {ENERGY_DRIFT_TOL:.1e}",
                file=sys.stderr,
            )
            return 1
        return 0

    if args.plant == "unreflected-rotor":
        case_d = CASES[3]
        w_ref = exact_omega(case_d["k"], case_d["j1"], case_d["j2"])
        w_unref = exact_omega(case_d["k"], UNREFLECTED_J1, case_d["j2"])
        rel = abs(w_unref - w_ref) / w_ref
        print(
            json.dumps(
                {
                    "plant": "unreflected-rotor",
                    "case": "D",
                    "omega_reflected": round(w_ref, 6),
                    "omega_unreflected": round(w_unref, 6),
                    "rel_error": round(rel, 6),
                },
                sort_keys=True,
            )
        )
        if rel > FALSIFIER_REL_TOL:
            print(
                f"PLANT CAUGHT unreflected-rotor: omega_unreflected={w_unref:.2f} rad/s vs {w_ref:.2f} rad/s (rel={rel:.4f} > 0.01)",
                file=sys.stderr,
            )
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
