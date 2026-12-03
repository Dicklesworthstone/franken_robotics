#!/usr/bin/env python3
"""PILOT-SKEL-06 (N14b-27): Capability tables and composed quasi-static screen pilot.

Standalone experiment outside the Cargo workspace (zero production code):
  1. Exact rational verification (fractions.Fraction) of all four hand cases
     and the Farkas infeasibility certificate of the shifted case (residual == 0).
  2. Support-function outer half-spaces and attaining-vertex inner hulls for an
     inclined 30 deg one-joint leg with friction cone mu = 0.5 across 6, 26, and
     98 lattice directions on S^2, solved via SciPy HiGHS linear programming.
  3. 1,000 seeded random quasi-static stance cases comparing exact feasibility
     against outer exclusion, inner witness admission, and unresolved verdicts.
  4. Three declared negative-control plants (`inward-outer`, `outward-inner`,
     `stance-blind`) demonstrating that the falsifier catches unsound screens.
"""

from __future__ import annotations

import argparse
import hashlib
import json
import math
import platform
import subprocess
import sys
import time
from fractions import Fraction
from pathlib import Path
from typing import Any

import numpy as np
import scipy
from scipy.optimize import linprog

PILOT_ID = "PILOT-SKEL-06"
BEAD_ID = "N14b-27"
AUTHORITY_MODEL = "independent-foot-forces"
PROTOCOL_REL = "docs/pilots/skel-capability-stance.md"

# Frozen constants (matching docs/pilots/skel-capability-stance.md)
G_RATIONAL = Fraction(981, 100)
L_RATIONAL = Fraction(1, 4)
TAU_MAX_RATIONAL = Fraction(10, 1)
FOOT_HALF_SPAN_RATIONAL = Fraction(1, 5)
MAX_VERT_FORCE_RATIONAL = TAU_MAX_RATIONAL / L_RATIONAL  # 40 N exact

FOOT_NAMES = ("FL", "FR", "RL", "RR")
# Square stance feet at (+/-0.2, +/-0.2) m, front legs (+x) sloping +x outward,
# rear legs (-x) sloping -x outward (180 deg z-rotation of the single leg table).
FOOT_COORDS_RATIONAL = {
    "FL": (Fraction(1, 5), Fraction(1, 5)),
    "FR": (Fraction(1, 5), Fraction(-1, 5)),
    "RL": (Fraction(-1, 5), Fraction(1, 5)),
    "RR": (Fraction(-1, 5), Fraction(-1, 5)),
}
FOOT_COORDS_F64 = {k: (float(v[0]), float(v[1])) for k, v in FOOT_COORDS_RATIONAL.items()}
FOOT_X_SIGN = {"FL": 1.0, "FR": 1.0, "RL": -1.0, "RR": -1.0}

STANCE_SETS: tuple[tuple[str, ...], ...] = (
    ("FL", "FR", "RL", "RR"),
    ("FL", "FR", "RL"),
    ("FL", "FR", "RR"),
    ("FL", "RL", "RR"),
    ("FR", "RL", "RR"),
    ("FL", "RR"),
    ("FR", "RL"),
)

INCLINED_SLOPE_DEG = 30.0
FRICTION_MU = 0.5
CONE_SIDES = 16
OUTER_SAFETY_PAD = 1e-9
INNER_SAFETY_SHRINK = 1e-9
LP_TOL = 1e-9


def compute_blake3_hex(path: Path) -> str:
    """Compute canonical BLAKE3 hex digest using local `b3sum`."""
    out = subprocess.check_output(["b3sum", "--no-names", str(path)], text=True).strip()
    if len(out) != 64:
        raise RuntimeError(f"unexpected b3sum output for {path}: {out!r}")
    return out


def lattice_directions(level: int) -> np.ndarray:
    """Generate primitive normalized directions on S^2:
      - level 0 (axis-aligned): 6 directions
      - level 1 ({-1, 0, 1}^3 \\ {0}): 26 directions
      - level 2 ({-2, -1, 0, 1, 2}^3 \\ {0} primitive rays): 98 directions
    """
    dirs: list[tuple[int, int, int]] = []
    if level == 0:
        raw = [(1, 0, 0), (-1, 0, 0), (0, 1, 0), (0, -1, 0), (0, 0, 1), (0, 0, -1)]
    else:
        rng = range(-level, level + 1)
        seen: set[tuple[int, int, int]] = set()
        raw = []
        for ix in rng:
            for iy in rng:
                for iz in rng:
                    if ix == 0 and iy == 0 and iz == 0:
                        continue
                    g = math.gcd(abs(ix), math.gcd(abs(iy), abs(iz)))
                    prim = (ix // g, iy // g, iz // g)
                    if prim not in seen:
                        seen.add(prim)
                        raw.append(prim)
    raw.sort()
    dirs.extend(raw)
    arr = np.array(dirs, dtype=np.float64)
    norms = np.linalg.norm(arr, axis=1, keepdims=True)
    return arr / norms


def build_inclined_leg_constraints() -> tuple[np.ndarray, np.ndarray]:
    """Return exact linear half-space constraints A_leg @ f <= b_leg in local leg frame (fx, fy, fz)."""
    alpha = math.radians(INCLINED_SLOPE_DEG)
    ca = math.cos(alpha)
    sa = math.sin(alpha)
    link_l = float(L_RATIONAL)
    tau_max = float(TAU_MAX_RATIONAL)

    rows: list[list[float]] = []
    rhs: list[float] = []

    # 1. Unilateral normal contact: -fz <= 0
    rows.append([0.0, 0.0, -1.0])
    rhs.append(0.0)

    # 2. 16-sided regular polyhedral friction cone strictly inscribed in sqrt(fx^2 + fy^2) <= mu * fz:
    #    vertices lie on the circle at angles 2*pi*j/16 (including (+/-mu*fz, 0, fz)),
    #    so facet normals sit at (2*k + 1)*pi/16 with RHS mu * cos(pi/16) * fz.
    cos_half_step = math.cos(math.pi / CONE_SIDES)
    for k in range(CONE_SIDES):
        theta = (2.0 * k + 1.0) * math.pi / CONE_SIDES
        rows.append([math.cos(theta), math.sin(theta), -FRICTION_MU * cos_half_step])
        rhs.append(0.0)

    # 3. Joint torque bounds: |L * (cos(alpha) * fz + sin(alpha) * fx)| <= tau_max
    rows.append([link_l * sa, 0.0, link_l * ca])
    rhs.append(tau_max)
    rows.append([-link_l * sa, 0.0, -link_l * ca])
    rhs.append(tau_max)

    return np.array(rows, dtype=np.float64), np.array(rhs, dtype=np.float64)


def build_capability_table(
    a_leg: np.ndarray,
    b_leg: np.ndarray,
    directions: np.ndarray,
    plant: str | None,
) -> tuple[np.ndarray, np.ndarray, np.ndarray]:
    """Compute outer half-spaces (U, h) and inner attaining vertices V for one leg module."""
    bounds = [(None, None), (None, None), (0.0, None)]
    h_vals = np.zeros(directions.shape[0], dtype=np.float64)
    raw_verts: list[np.ndarray] = [np.array([0.0, 0.0, 0.0], dtype=np.float64)]

    for idx, u in enumerate(directions):
        res = linprog(c=-u, A_ub=a_leg, b_ub=b_leg, bounds=bounds, method="highs")
        if not res.success or res.x is None:
            raise RuntimeError(f"support-function LP failed on direction {idx}: {res.message}")
        v = np.asarray(res.x, dtype=np.float64)
        # Verify attaining vertex strictly satisfies exact leg constraints within solver tol
        max_viol = float(np.max(a_leg @ v - b_leg))
        if max_viol > 1e-7:
            raise RuntimeError(f"attaining vertex violated exact leg constraint by {max_viol}")
        h_exact = float(u @ v)
        h_vals[idx] = h_exact + OUTER_SAFETY_PAD
        raw_verts.append(v)

    # Deduplicate vertices within 1e-7 N
    uniq: list[np.ndarray] = []
    for v in raw_verts:
        if not any(float(np.linalg.norm(v - q)) < 1e-7 for q in uniq):
            uniq.append(v)
    verts = np.array(uniq, dtype=np.float64)

    # Contract vertices microscopically toward strictly-interior anchor so W_inner <= W_leg strictly
    interior = np.array([0.0, 0.0, 10.0], dtype=np.float64)
    assert float(np.max(a_leg @ interior - b_leg)) < -1e-3
    verts = interior + (1.0 - INNER_SAFETY_SHRINK) * (verts - interior)
    # Keep exact origin 0 inside inner hull (unloaded foot is always exactly feasible)
    verts[0] = np.array([0.0, 0.0, 0.0], dtype=np.float64)

    # Apply declared negative-control plants
    if plant == "inward-outer":
        h_vals = h_vals * 0.99
    elif plant == "outward-inner":
        verts = verts * 1.01

    return directions, h_vals, verts


def solve_equilibrium_halfspaces(
    stance: tuple[str, ...],
    mass_kg: float,
    com_x: float,
    com_y: float,
    a_local: np.ndarray,
    b_local: np.ndarray,
) -> tuple[bool, float]:
    """Solve static 6-DOF equilibrium with foot forces in local half-space polytope A_local f <= b_local."""
    t0 = time.perf_counter()
    n_feet = len(stance)
    weight = mass_kg * float(G_RATIONAL)

    # Variables: [fx_0, fy_0, fz_0, ..., fx_{k-1}, fy_{k-1}, fz_{k-1}] in world frame
    a_eq = np.zeros((6, 3 * n_feet), dtype=np.float64)
    for i, foot in enumerate(stance):
        px, py = FOOT_COORDS_F64[foot]
        c0 = 3 * i
        # sum fx = 0
        a_eq[0, c0] = 1.0
        # sum fy = 0
        a_eq[1, c0 + 1] = 1.0
        # sum fz = W
        a_eq[2, c0 + 2] = 1.0
        # roll moment: sum py * fz = com_y * W
        a_eq[3, c0 + 2] = py
        # pitch moment: sum (-px) * fz = -com_x * W
        a_eq[4, c0 + 2] = -px
        # yaw moment: sum (px * fy - py * fx) = 0
        a_eq[5, c0] = -py
        a_eq[5, c0 + 1] = px
    b_eq = np.array([0.0, 0.0, weight, com_y * weight, -com_x * weight, 0.0], dtype=np.float64)

    m_con = a_local.shape[0]
    a_ub = np.zeros((n_feet * m_con, 3 * n_feet), dtype=np.float64)
    b_ub = np.zeros(n_feet * m_con, dtype=np.float64)
    for i, foot in enumerate(stance):
        sgn = FOOT_X_SIGN[foot]
        # World -> local rotation R_z(0) for front (+1), R_z(pi) for rear (-1): (fx, fy, fz) -> (sgn*fx, sgn*fy, fz)
        a_world = a_local.copy()
        a_world[:, 0] *= sgn
        a_world[:, 1] *= sgn
        a_ub[i * m_con : (i + 1) * m_con, 3 * i : 3 * i + 3] = a_world
        b_ub[i * m_con : (i + 1) * m_con] = b_local

    res = linprog(
        c=np.zeros(3 * n_feet, dtype=np.float64),
        A_ub=a_ub,
        b_ub=b_ub,
        A_eq=a_eq,
        b_eq=b_eq,
        bounds=[(None, None)] * (3 * n_feet),
        method="highs",
    )
    dt_ms = (time.perf_counter() - t0) * 1000.0
    return bool(res.success), dt_ms


def solve_equilibrium_inner(
    stance: tuple[str, ...],
    mass_kg: float,
    com_x: float,
    com_y: float,
    verts_local: np.ndarray,
) -> tuple[bool, float]:
    """Solve static 6-DOF equilibrium with each stance foot force in conv(R_i * verts_local)."""
    t0 = time.perf_counter()
    n_feet = len(stance)
    n_v = verts_local.shape[0]
    weight = mass_kg * float(G_RATIONAL)
    n_vars = n_feet * n_v

    # Equality rows: 6 equilibrium equations + n_feet convexity equations (sum_j lambda_{i,j} == 1)
    a_eq = np.zeros((6 + n_feet, n_vars), dtype=np.float64)
    b_eq = np.zeros(6 + n_feet, dtype=np.float64)
    b_eq[2] = weight
    b_eq[3] = com_y * weight
    b_eq[4] = -com_x * weight

    for i, foot in enumerate(stance):
        px, py = FOOT_COORDS_F64[foot]
        sgn = FOOT_X_SIGN[foot]
        c0 = i * n_v
        c1 = c0 + n_v
        fx = sgn * verts_local[:, 0]
        fy = sgn * verts_local[:, 1]
        fz = verts_local[:, 2]

        a_eq[0, c0:c1] = fx
        a_eq[1, c0:c1] = fy
        a_eq[2, c0:c1] = fz
        a_eq[3, c0:c1] = py * fz
        a_eq[4, c0:c1] = -px * fz
        a_eq[5, c0:c1] = px * fy - py * fx

        a_eq[6 + i, c0:c1] = 1.0
        b_eq[6 + i] = 1.0

    res = linprog(
        c=np.zeros(n_vars, dtype=np.float64),
        A_eq=a_eq,
        b_eq=b_eq,
        bounds=[(0.0, 1.0)] * n_vars,
        method="highs",
    )
    dt_ms = (time.perf_counter() - t0) * 1000.0
    return bool(res.success), dt_ms


def evaluate_hand_cases(plant: str | None) -> tuple[list[dict[str, Any]], list[dict[str, Any]]]:
    """Exact rational evaluation of the 4 horizontal-leg hand cases + plant sensitivity checks."""
    # Exact horizontal leg capability: fz in [0, 40] N.
    f_cap = MAX_VERT_FORCE_RATIONAL  # 40 N
    outer_cap = f_cap * Fraction(99, 100) if plant == "inward-outer" else f_cap
    inner_cap = f_cap * Fraction(101, 100) if plant == "outward-inner" else f_cap

    def solve_horizontal_exact(
        stance: tuple[str, ...],
        mass: Fraction,
        com_x: Fraction,
        cap: Fraction,
    ) -> tuple[bool, Fraction, Fraction]:
        """Closed-form exact feasibility for horizontal-leg square stance with com_y = 0."""
        weight = mass * G_RATIONAL
        front_feet = [f for f in stance if FOOT_COORDS_RATIONAL[f][0] > 0]
        rear_feet = [f for f in stance if FOOT_COORDS_RATIONAL[f][0] < 0]
        span = FOOT_HALF_SPAN_RATIONAL  # 1/5 m
        # sum f_front + sum f_rear = W; span * (sum f_front - sum f_rear) = com_x * W
        f_front_req = (span + com_x) * weight / (2 * span)
        f_rear_req = (span - com_x) * weight / (2 * span)
        front_cap = len(front_feet) * cap
        rear_cap = len(rear_feet) * cap
        # Also need roll balance (com_y == 0) across symmetric y pairs:
        # For 4-foot or diagonal 2-foot stance, symmetric distribution exists iff front/rear caps hold
        # and each individual foot on a diagonal carries the full front or rear share.
        if len(stance) == 2:
            per_foot_req = max(f_front_req, f_rear_req)
            feasible = (
                f_front_req >= 0
                and f_rear_req >= 0
                and f_front_req == f_rear_req
                and per_foot_req <= cap
            )
            return feasible, per_foot_req, cap
        feasible = (
            f_front_req >= 0
            and f_rear_req >= 0
            and f_front_req <= front_cap
            and f_rear_req <= rear_cap
        )
        return feasible, f_front_req, front_cap

    specs = [
        (
            "H1_centered_4foot",
            Fraction(16, 1),
            Fraction(0, 1),
            ("FL", "FR", "RL", "RR"),
            "39.24",
            "981/25",
        ),
        (
            "H2_shifted_4foot",
            Fraction(16, 1),
            Fraction(1, 20),
            ("FL", "FR", "RL", "RR"),
            "98.1",
            "981/10",
        ),
        (
            "H3_trot_counterexample",
            Fraction(16, 1),
            Fraction(0, 1),
            ("FL", "RR"),
            "78.48",
            "1962/25",
        ),
        (
            "H4_boundary_exact",
            Fraction(16000, 981),
            Fraction(0, 1),
            ("FL", "FR", "RL", "RR"),
            "40",
            "40/1",
        ),
    ]

    results: list[dict[str, Any]] = []
    unsound: list[dict[str, Any]] = []

    for cid, mass, com_x, stance, expected_dec, expected_rat in specs:
        weight = mass * G_RATIONAL
        exact_feas, req_val, cap_val = solve_horizontal_exact(stance, mass, com_x, f_cap)
        screen_stance = ("FL", "FR", "RL", "RR") if plant == "stance-blind" else stance
        outer_feas, _, _ = solve_horizontal_exact(screen_stance, mass, com_x, outer_cap)
        inner_feas, _, _ = solve_horizontal_exact(screen_stance, mass, com_x, inner_cap)

        if not outer_feas:
            verdict = "outer"
        elif inner_feas:
            verdict = "inner"
        else:
            verdict = "unresolved"

        cert: dict[str, Any] | None = None
        if cid == "H2_shifted_4foot":
            # Farkas certificate: 0.2 * (sum f_i - W) + 1.0 * (sum x_i f_i - 0.05 W) = 0
            # => 0.4 * (f_FL + f_FR) = 0.25 * W = 981/25 = 39.24 N*m > 0.4 * 80 = 32 N*m
            y_force = Fraction(1, 5)
            y_pitch = Fraction(1, 1)
            coeff_fl = y_force + y_pitch * FOOT_COORDS_RATIONAL["FL"][0]  # 2/5
            coeff_fr = y_force + y_pitch * FOOT_COORDS_RATIONAL["FR"][0]  # 2/5
            coeff_rl = y_force + y_pitch * FOOT_COORDS_RATIONAL["RL"][0]  # 0
            coeff_rr = y_force + y_pitch * FOOT_COORDS_RATIONAL["RR"][0]  # 0
            lhs_max = (coeff_fl + coeff_fr) * f_cap  # 32 N*m
            rhs_val = y_force * weight + y_pitch * (com_x * weight)  # 981/25 = 39.24 N*m
            # Exact certificate identity check: residual == 0
            residual = (coeff_rl + coeff_rr) + (lhs_max - Fraction(32, 1)) + (rhs_val - Fraction(981, 25))
            cert = {
                "multipliers": {"y_force": str(y_force), "y_pitch": str(y_pitch)},
                "foot_coefficients": {
                    "FL": str(coeff_fl),
                    "FR": str(coeff_fr),
                    "RL": str(coeff_rl),
                    "RR": str(coeff_rr),
                },
                "lhs_max_nm": str(lhs_max),
                "rhs_required_nm": str(rhs_val),
                "deficit_nm": str(rhs_val - lhs_max),
                "residual": str(residual),
            }

        per_foot_case = cid in ("H1_centered_4foot", "H4_boundary_exact")
        per_foot_str = (
            f"{(weight / 4).numerator}/{(weight / 4).denominator}"
            if per_foot_case
            else f"{req_val.numerator}/{req_val.denominator}"
        )
        effective_cap = f_cap if per_foot_case else cap_val
        entry = {
            "case_id": cid,
            "mass_kg_rational": f"{mass.numerator}/{mass.denominator}",
            "weight_n_rational": f"{weight.numerator}/{weight.denominator}",
            "com_x_m_rational": f"{com_x.numerator}/{com_x.denominator}",
            "stance": list(stance),
            "exact_feasible": exact_feas,
            "verdict": verdict,
            "key_force_n_rational": per_foot_str,
            "key_force_n_decimal": expected_dec,
            "expected_rational": expected_rat,
            "capacity_n_rational": f"{effective_cap.numerator}/{effective_cap.denominator}",
            "certificate": cert,
        }
        results.append(entry)

        if exact_feas and verdict == "outer":
            unsound.append({"kind": "unsound-outer-exclusion", "case_id": cid, "detail": entry})
        elif (not exact_feas) and verdict == "inner":
            unsound.append({"kind": "unsound-inner-admission", "case_id": cid, "detail": entry})

    return results, unsound


def deterministic_uniform(seed: int, index: int, channel: int) -> float:
    """Deterministic uniform [0, 1) from SHA-256(seed, index, channel)."""
    digest = hashlib.sha256(f"PILOT-SKEL-06:{seed}:{index}:{channel}".encode("ascii")).digest()
    u64 = int.from_bytes(digest[:8], "big")
    return u64 / float(1 << 64)


def generate_random_cases(seed: int, count: int) -> list[dict[str, Any]]:
    cases: list[dict[str, Any]] = []
    for idx in range(count):
        ux = deterministic_uniform(seed, idx, 0)
        uy = deterministic_uniform(seed, idx, 1)
        um = deterministic_uniform(seed, idx, 2)
        us = deterministic_uniform(seed, idx, 3)
        com_x = -0.15 + 0.30 * ux
        com_y = -0.15 + 0.30 * uy
        mass_kg = 8.0 + 12.0 * um
        stance_idx = min(len(STANCE_SETS) - 1, int(us * len(STANCE_SETS)))
        cases.append(
            {
                "case_index": idx,
                "com_x": com_x,
                "com_y": com_y,
                "mass_kg": mass_kg,
                "stance": STANCE_SETS[stance_idx],
            }
        )
    return cases


def main() -> int:
    parser = argparse.ArgumentParser(description="Run PILOT-SKEL-06 (N14b-27) capability stance pilot.")
    parser.add_argument("--seed", type=int, default=20261203, help="Deterministic case seed")
    parser.add_argument("--count", type=int, default=1000, help="Number of random cases")
    parser.add_argument(
        "--plant",
        choices=["none", "inward-outer", "outward-inner", "stance-blind"],
        default="none",
        help="Optional negative-control plant",
    )
    parser.add_argument("--out", type=Path, required=True, help="Output canonical JSON receipt path")
    parser.add_argument("--ndjson", type=Path, default=None, help="Optional per-case NDJSON metrics path")
    args = parser.parse_args()

    repo_root = Path(__file__).resolve().parents[2]
    protocol_path = repo_root / PROTOCOL_REL
    protocol_blake3 = compute_blake3_hex(protocol_path)
    plant = None if args.plant == "none" else args.plant

    # Analytic inclined-leg known answers from N14b-27:
    alpha_rad = math.radians(INCLINED_SLOPE_DEG)
    inclined_max_fz = float(TAU_MAX_RATIONAL) / (
        float(L_RATIONAL) * (math.cos(alpha_rad) - FRICTION_MU * math.sin(alpha_rad))
    )
    critical_slope_deg = math.degrees(math.atan(1.0 / FRICTION_MU))

    # 1. Exact rational hand cases
    hand_results, hand_unsound = evaluate_hand_cases(plant)

    # 2. Exact leg polytope + tables for 6, 26, and 98 directions
    a_leg, b_leg = build_inclined_leg_constraints()
    dir_configs = [(6, 0), (26, 1), (98, 2)]
    tables: dict[int, tuple[np.ndarray, np.ndarray, np.ndarray]] = {}
    for expected_n, level in dir_configs:
        dirs = lattice_directions(level)
        if dirs.shape[0] != expected_n:
            raise RuntimeError(f"direction count mismatch for level {level}: got {dirs.shape[0]}, expected {expected_n}")
        tables[expected_n] = build_capability_table(a_leg, b_leg, dirs, plant)

    # 3. 1,000 random cases
    cases = generate_random_cases(args.seed, args.count)
    exact_answers: list[tuple[bool, float]] = [
        solve_equilibrium_halfspaces(
            c["stance"], c["mass_kg"], c["com_x"], c["com_y"], a_leg, b_leg
        )
        for c in cases
    ]

    direction_summaries: dict[str, dict[str, Any]] = {}
    random_unsound: list[dict[str, Any]] = []
    ndjson_lines: list[str] = []

    for n_dirs, _ in dir_configs:
        u_mat, h_vec, v_mat = tables[n_dirs]
        confusion = {
            "exact_feasible_outer": 0,
            "exact_feasible_inner": 0,
            "exact_feasible_unresolved": 0,
            "exact_infeasible_outer": 0,
            "exact_infeasible_inner": 0,
            "exact_infeasible_unresolved": 0,
        }
        unsound_exclusions = 0
        unsound_admissions = 0

        for c, (exact_feas, dt_exact_ms) in zip(cases, exact_answers):
            screen_stance = ("FL", "FR", "RL", "RR") if plant == "stance-blind" else c["stance"]
            outer_feas, dt_outer_ms = solve_equilibrium_halfspaces(
                screen_stance, c["mass_kg"], c["com_x"], c["com_y"], u_mat, h_vec
            )
            if not outer_feas:
                verdict = "outer"
                dt_inner_ms = 0.0
            else:
                inner_feas, dt_inner_ms = solve_equilibrium_inner(
                    screen_stance, c["mass_kg"], c["com_x"], c["com_y"], v_mat
                )
                verdict = "inner" if inner_feas else "unresolved"

            key = f"exact_{'feasible' if exact_feas else 'infeasible'}_{verdict}"
            confusion[key] += 1

            if exact_feas and verdict == "outer":
                unsound_exclusions += 1
                if len(random_unsound) < 10:
                    random_unsound.append(
                        {
                            "kind": "unsound-outer-exclusion",
                            "directions": n_dirs,
                            "case_index": c["case_index"],
                            "stance": list(c["stance"]),
                            "mass_kg": round(c["mass_kg"], 6),
                            "com_x": round(c["com_x"], 6),
                            "com_y": round(c["com_y"], 6),
                        }
                    )
            elif (not exact_feas) and verdict == "inner":
                unsound_admissions += 1
                if len(random_unsound) < 10:
                    random_unsound.append(
                        {
                            "kind": "unsound-inner-admission",
                            "directions": n_dirs,
                            "case_index": c["case_index"],
                            "stance": list(c["stance"]),
                            "mass_kg": round(c["mass_kg"], 6),
                            "com_x": round(c["com_x"], 6),
                            "com_y": round(c["com_y"], 6),
                        }
                    )

            if n_dirs == 26 and args.ndjson is not None:
                ndjson_lines.append(
                    json.dumps(
                        {
                            "event": "metric",
                            "pilot_id": PILOT_ID,
                            "bead": BEAD_ID,
                            "directions": n_dirs,
                            "case_index": c["case_index"],
                            "stance": list(c["stance"]),
                            "mass_kg": round(c["mass_kg"], 6),
                            "com_x_m": round(c["com_x"], 6),
                            "com_y_m": round(c["com_y"], 6),
                            "exact_feasible": exact_feas,
                            "verdict": verdict,
                            "exact_ms": round(dt_exact_ms, 4),
                            "outer_ms": round(dt_outer_ms, 4),
                            "inner_ms": round(dt_inner_ms, 4),
                        },
                        sort_keys=True,
                        separators=(",", ":"),
                    )
                )

        unresolved_count = (
            confusion["exact_feasible_unresolved"] + confusion["exact_infeasible_unresolved"]
        )
        total_cells = sum(confusion.values())
        assert total_cells == args.count, f"confusion sum {total_cells} != {args.count}"
        direction_summaries[str(n_dirs)] = {
            "directions": n_dirs,
            "inner_vertex_count": int(v_mat.shape[0]),
            "confusion": confusion,
            "total_cases": total_cells,
            "unresolved_count": unresolved_count,
            "unresolved_share": f"{unresolved_count}/{total_cells}",
            "unresolved_share_decimal": f"{unresolved_count / total_cells:.4f}",
            "unsound_exclusions": unsound_exclusions,
            "unsound_admissions": unsound_admissions,
        }

    primary = direction_summaries["26"]
    total_unsound_exclusions = sum(
        1 for u in hand_unsound if u["kind"] == "unsound-outer-exclusion"
    ) + sum(s["unsound_exclusions"] for s in direction_summaries.values())
    total_unsound_admissions = sum(
        1 for u in hand_unsound if u["kind"] == "unsound-inner-admission"
    ) + sum(s["unsound_admissions"] for s in direction_summaries.values())
    falsifier_holds = (total_unsound_exclusions > 0) or (total_unsound_admissions > 0)

    receipt = {
        "schema": "frob.pilot.receipt/1",
        "pilot_id": PILOT_ID,
        "bead": BEAD_ID,
        "authority_model": AUTHORITY_MODEL,
        "protocol_path": PROTOCOL_REL,
        "protocol_blake3": f"blake3:{protocol_blake3}",
        "plant": args.plant,
        "seed": args.seed,
        "random_case_count": args.count,
        "tool": {
            "script": "tools/pilots/capability_stance.py",
            "python": platform.python_version(),
            "scipy": scipy.__version__,
            "numpy": np.__version__,
            "lp_method": "highs",
        },
        "analytic_known_answers": {
            "horizontal_max_vertical_force_n": "40",
            "inclined_30deg_max_vertical_force_n": f"{inclined_max_fz:.2f}",
            "critical_unbounded_slope_deg": f"{critical_slope_deg:.2f}",
        },
        "hand_cases": hand_results,
        "direction_results": direction_summaries,
        "primary_26_confusion": primary["confusion"],
        "unsound_exclusions_total": total_unsound_exclusions,
        "unsound_admissions_total": total_unsound_admissions,
        "unsound_witnesses": hand_unsound + random_unsound,
        "falsifier_holds": falsifier_holds,
        "verdict": "falsifier-holds" if falsifier_holds else "falsifier-rejected",
        "limits": [
            "No hardware/actuator/material cards (nominal paper parameters only).",
            "No joint velocities, speed-torque curves, duty cycles, thermal/heat limits, or power-bus budgets.",
            "No pose cells (one fixed pose per leg rather than a workspace pose box).",
            "No rigid-body dynamics or moving-base coupling (quasi-static force-only equilibrium).",
            "Independent foot-force authority model only (passive equal-spring load sharing yields different verdicts).",
            "No production workspace code (frob-analyze tables and composed screen deferred to N14b-28 and N14b-29).",
        ],
    }

    args.out.parent.mkdir(parents=True, exist_ok=True)
    args.out.write_text(json.dumps(receipt, sort_keys=True, indent=2) + "\n", encoding="utf-8")

    if args.ndjson is not None:
        args.ndjson.parent.mkdir(parents=True, exist_ok=True)
        args.ndjson.write_text("\n".join(ndjson_lines) + ("\n" if ndjson_lines else ""), encoding="utf-8")

    summary_line = {
        "pilot_id": PILOT_ID,
        "plant": args.plant,
        "protocol_blake3": f"blake3:{protocol_blake3}",
        "verdict": receipt["verdict"],
        "falsifier_holds": falsifier_holds,
        "unsound_exclusions_total": total_unsound_exclusions,
        "unsound_admissions_total": total_unsound_admissions,
        "unresolved_6": direction_summaries["6"]["unresolved_share"],
        "unresolved_26": direction_summaries["26"]["unresolved_share"],
        "unresolved_98": direction_summaries["98"]["unresolved_share"],
        "confusion_26": primary["confusion"],
    }
    print(json.dumps(summary_line, sort_keys=True))

    if falsifier_holds:
        first_bad = (hand_unsound + random_unsound)[0]
        print(
            f"FALSIFIER HELD (plant={args.plant}): first unsound verdict = {json.dumps(first_bad, sort_keys=True)}",
            file=sys.stderr,
        )
        return 2
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
