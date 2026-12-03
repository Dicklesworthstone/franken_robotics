#!/usr/bin/env python3
"""PILOT-SKEL-03 (N14b-14): Preflight stage 7 doorway clearance-complex pilot.

Standalone experiment outside the Cargo workspace (zero production code):
  1. Exact closed-form signed clearance c(x, y, psi) of a 0.48 m x 0.64 m rigid
     box (reference radius rho = 0.40 m) against a thin wall at x = 0 with a
     centred doorway of width d in {0.54 m, 0.46 m}.
  2. Builds the three C-space lattices (Delta = 50 mm / 32 headings,
     12.5 mm / 128 headings, 5 mm / 512 headings), applies the two-sided cell
     clearance rule e = (Delta/2)*sqrt(2) + rho*(delta/2), and runs face-connected
     component labeling (with periodic psi wrap) to report witness, cut, or
     unresolved.
  3. Independently runs a 4x-finer brute-force rectangle-vs-wall collision grid
     (Delta = 1.25 mm, 2,048 headings) without the error rule e to establish
     ground-truth passability for each door.
  4. Evaluates the plan's near-fit unresolved share on uniform home doors
     [0.70, 0.90] m vs uniform bases [0.45, 0.70] m at the default lattice.
  5. Exercises two negative-control mutants (`mutant-a`: outer-complex witness;
     `mutant-b`: reference-point-only clearance), each of which must trip the
     falsifier.
"""

from __future__ import annotations

import argparse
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
from scipy import ndimage

PILOT_ID = "PILOT-SKEL-03"
BEAD_ID = "N14b-14"
PROTOCOL_REL = "docs/pilots/skel-stage7-doorway.md"

BOX_WIDTH_M = 0.48
BOX_LENGTH_M = 0.64
HALF_LEN_A = 0.32  # x' half-extent (length / 2)
HALF_WID_B = 0.24  # y' half-extent (width / 2)
REF_RADIUS_RHO = 0.40  # exact sqrt(0.32^2 + 0.24^2)

CORRIDOR_X_HALF_M = 0.50
CORRIDOR_Y_HALF_M = 0.35
STAGE_BUDGET_S = 2.0

LATTICES: tuple[dict[str, Any], ...] = (
    {
        "name": "default",
        "delta_m": 0.050,
        "delta_mm": 50.0,
        "headings": 32,
        "expected_e_mm": 74.6,
        "expected_passable": "unresolved",
        "expected_impassable": "unresolved",
    },
    {
        "name": "medium",
        "delta_m": 0.0125,
        "delta_mm": 12.5,
        "headings": 128,
        "expected_e_mm": 18.7,
        "expected_passable": "witness",
        "expected_impassable": "unresolved",
    },
    {
        "name": "finest",
        "delta_m": 0.005,
        "delta_mm": 5.0,
        "headings": 512,
        "expected_e_mm": 6.0,
        "expected_passable": "witness",
        "expected_impassable": "cut",
    },
)

DOORS: tuple[dict[str, Any], ...] = (
    {"name": "passable_0.54m", "width_m": 0.54, "expected_truth": True, "key": "expected_passable"},
    {"name": "impassable_0.46m", "width_m": 0.46, "expected_truth": False, "key": "expected_impassable"},
)


def compute_blake3_hex(path: Path) -> str:
    out = subprocess.check_output(["b3sum", "--no-names", str(path)], text=True).strip()
    if len(out) != 64:
        raise RuntimeError(f"unexpected b3sum output for {path}: {out!r}")
    return out


def cell_error_terms_m(delta_m: float, headings: int) -> tuple[float, float, float]:
    """Return (trans_term, rot_term, total_e) in metres."""
    delta_psi = 2.0 * math.pi / float(headings)
    trans = 0.5 * delta_m * math.sqrt(2.0)
    rot = REF_RADIUS_RHO * 0.5 * delta_psi
    return trans, rot, trans + rot


def signed_clearance_slice(
    x_grid: np.ndarray,
    y_grid: np.ndarray,
    psi: float,
    half_door: float,
    reference_point_only: bool = False,
) -> np.ndarray:
    """Exact signed clearance c(x, y, psi) on a 2D (nx, ny) grid for fixed heading psi.

    Positive = disjoint Euclidean distance to thin wall W+ U W-;
    Zero/negative = minus maximum penetration depth into W+ U W-.
    """
    if reference_point_only:
        # Mutant B: distance from single reference point (x, y) to thin wall rays W+ / W-.
        d_plus = np.hypot(x_grid, np.maximum(half_door - y_grid, 0.0))
        d_minus = np.hypot(x_grid, np.maximum(y_grid + half_door, 0.0))
        return np.minimum(d_plus, d_minus)

    c = math.cos(psi)
    s = math.sin(psi)
    a = HALF_LEN_A
    b = HALF_WID_B

    # 1. Exact positive distance assuming disjoint:
    #    min over (a) jamb tips (0, +/-h) to box B, and (b) 4 box corners to rays W+ / W-.
    # (a) Jamb tips in box local frame: dx = -x, dy = +/-h - y
    u_jp = -x_grid * c + (half_door - y_grid) * s
    v_jp = x_grid * s + (half_door - y_grid) * c
    dist_jp = np.hypot(np.maximum(np.abs(u_jp) - a, 0.0), np.maximum(np.abs(v_jp) - b, 0.0))

    u_jm = -x_grid * c + (-half_door - y_grid) * s
    v_jm = x_grid * s + (-half_door - y_grid) * c
    dist_jm = np.hypot(np.maximum(np.abs(u_jm) - a, 0.0), np.maximum(np.abs(v_jm) - b, 0.0))

    min_ext = np.minimum(dist_jp, dist_jm)

    # (b) 4 box corners to W+ (x=0, y_w >= h) and W- (x=0, y_w <= -h)
    for sx in (-a, a):
        for sy in (-b, b):
            cx = x_grid + sx * c - sy * s
            cy = y_grid + sx * s + sy * c
            dc_plus = np.hypot(cx, np.maximum(half_door - cy, 0.0))
            dc_minus = np.hypot(cx, np.maximum(cy + half_door, 0.0))
            min_ext = np.minimum(min_ext, np.minimum(dc_plus, dc_minus))

    # 2. Exact intersection of vertical line x = 0 with box B:
    #    u(t) = -x*c + t*s in [-a, a], v(t) = x*s + t*c in [-b, b], where t = y_w - y.
    eps = 1e-12
    t_lo = np.full_like(x_grid, -np.inf)
    t_hi = np.full_like(x_grid, np.inf)
    valid = np.ones(x_grid.shape, dtype=bool)

    if abs(s) > eps:
        t1 = (-a + x_grid * c) / s
        t2 = (a + x_grid * c) / s
        t_lo = np.maximum(t_lo, np.minimum(t1, t2))
        t_hi = np.minimum(t_hi, np.maximum(t1, t2))
    else:
        valid &= np.abs(-x_grid * c) <= a

    if abs(c) > eps:
        t1 = (-b - x_grid * s) / c
        t2 = (b - x_grid * s) / c
        t_lo = np.maximum(t_lo, np.minimum(t1, t2))
        t_hi = np.minimum(t_hi, np.maximum(t1, t2))
    else:
        valid &= np.abs(x_grid * s) <= b

    valid &= t_lo <= t_hi
    if not np.any(valid):
        return min_ext

    yw_lo = y_grid + t_lo
    yw_hi = y_grid + t_hi

    # Overlap with W+ ([half_door, inf)) and W- ((-inf, -half_door])
    hit_plus = valid & (yw_hi >= half_door)
    hit_minus = valid & (yw_lo <= -half_door)
    hit_any = hit_plus | hit_minus
    if not np.any(hit_any):
        return min_ext

    # Precompute candidate t values where concave piecewise-linear depth p(t) can peak
    cand_t: list[np.ndarray] = []
    if abs(s) > eps:
        cand_t.append((x_grid * c) / s)  # u == 0
    if abs(c) > eps:
        cand_t.append((-x_grid * s) / c)  # v == 0
    # Ridge intersections: (a - su*u) == (b - sv*v) for su, sv in {-1, +1}
    for su in (-1.0, 1.0):
        for sv in (-1.0, 1.0):
            denom = sv * c - su * s
            if abs(denom) > eps:
                # su*(-x*c + t*s) - sv*(x*s + t*c) = a - b
                # t*(su*s - sv*c) = (a - b) + su*x*c + sv*x*s
                t_ridge = ((b - a) - su * x_grid * c - sv * x_grid * s) / denom
                cand_t.append(t_ridge)

    def max_penetration_on_interval(
        mask: np.ndarray, lo_y: np.ndarray, hi_y: np.ndarray
    ) -> np.ndarray:
        pen = np.zeros_like(x_grid)
        if not np.any(mask):
            return pen
        lo_t = lo_y[mask] - y_grid[mask]
        hi_t = hi_y[mask] - y_grid[mask]
        xm = x_grid[mask]

        best = np.zeros_like(xm)
        # Always test interval endpoints lo_t and hi_t plus clamped ridge/zero candidates
        pts = [lo_t, hi_t] + [np.clip(ct[mask], lo_t, hi_t) for ct in cand_t]
        for pt in pts:
            u_val = -xm * c + pt * s
            v_val = xm * s + pt * c
            depth = np.minimum(a - np.abs(u_val), b - np.abs(v_val))
            best = np.maximum(best, np.maximum(depth, 0.0))
        pen[mask] = best
        return pen

    pen_plus = max_penetration_on_interval(hit_plus, np.maximum(yw_lo, half_door), yw_hi)
    pen_minus = max_penetration_on_interval(hit_minus, yw_lo, np.minimum(yw_hi, -half_door))
    pen_max = np.maximum(pen_plus, pen_minus)

    return np.where(hit_any, -pen_max, min_ext)


def has_face_connected_crossing(mask_3d: np.ndarray) -> bool:
    """Return True iff x=0 slice connects to x=-1 slice via 6-connected True cells with periodic psi."""
    # mask_3d shape: (nx, ny, npsi), periodic along axis 2 (psi).
    if not np.any(mask_3d[0]) or not np.any(mask_3d[-1]):
        return False

    struct = np.zeros((3, 3, 3), dtype=np.int8)
    struct[1, 1, 1] = 1
    struct[0, 1, 1] = 1
    struct[2, 1, 1] = 1
    struct[1, 0, 1] = 1
    struct[1, 2, 1] = 1
    struct[1, 1, 0] = 1
    struct[1, 1, 2] = 1

    labels, n_comp = ndimage.label(mask_3d, structure=struct)
    if n_comp == 0:
        return False

    # Union-Find to stitch periodic seam between psi=0 and psi=npsi-1
    parent = list(range(n_comp + 1))

    def find(x: int) -> int:
        while parent[x] != x:
            parent[x] = parent[parent[x]]
            x = parent[x]
        return x

    def union(a: int, b: int) -> None:
        ra, rb = find(a), find(b)
        if ra != rb:
            parent[ra] = rb

    seam0 = labels[:, :, 0]
    seam1 = labels[:, :, -1]
    both = (seam0 > 0) & (seam1 > 0)
    if np.any(both):
        pairs = np.unique(np.stack([seam0[both], seam1[both]], axis=1), axis=0)
        for la, lb in pairs:
            union(int(la), int(lb))

    start_labels = np.unique(labels[0])
    goal_labels = np.unique(labels[-1])
    start_roots = {find(int(l)) for l in start_labels if l > 0}
    goal_roots = {find(int(l)) for l in goal_labels if l > 0}
    return bool(start_roots & goal_roots)


def evaluate_lattice(
    door_width_m: float,
    delta_m: float,
    headings: int,
    mutant: str,
) -> dict[str, Any]:
    """Run the two-sided cell clearance rule + face-connected sweep on one (door, lattice)."""
    t0 = time.perf_counter()
    trans_m, rot_m, err_m = cell_error_terms_m(delta_m, headings)
    half_door = 0.5 * door_width_m

    # Centre-aligned symmetric grid so x=0, y=0, psi=0 are exact cell centres.
    nx_half = int(math.ceil(CORRIDOR_X_HALF_M / delta_m - 1e-12))
    ny_half = int(math.ceil(CORRIDOR_Y_HALF_M / delta_m - 1e-12))
    xs = np.arange(-nx_half, nx_half + 1, dtype=np.float64) * delta_m
    ys = np.arange(-ny_half, ny_half + 1, dtype=np.float64) * delta_m
    xg, yg = np.meshgrid(xs, ys, indexing="ij")

    # Exploit 180 deg box symmetry: c(x, y, psi + pi) == c(x, y, psi) -> compute half, mirror once.
    half_h = headings // 2
    assert headings % 2 == 0
    inner_half = np.zeros((xs.size, ys.size, half_h), dtype=bool)
    outer_half = np.zeros((xs.size, ys.size, half_h), dtype=bool)

    ref_only = mutant == "mutant-b"
    center_clearance_m = 0.0

    for k in range(half_h):
        psi = (2.0 * math.pi * k) / float(headings)
        c_slice = signed_clearance_slice(xg, yg, psi, half_door, reference_point_only=ref_only)
        if k == 0:
            center_clearance_m = float(c_slice[nx_half, ny_half])
        inner_half[:, :, k] = (c_slice - err_m) > 0.0
        outer_half[:, :, k] = (c_slice + err_m) > 0.0

    # Tile to full [0, 2*pi) lattice for exact periodic face-connected sweep
    inner_full = np.concatenate([inner_half, inner_half], axis=2)
    outer_full = np.concatenate([outer_half, outer_half], axis=2)

    if mutant == "mutant-a":
        # Mutant A (negative control): erroneously builds witness from outer complex (c + e > 0)
        witness = has_face_connected_crossing(outer_full)
    else:
        witness = has_face_connected_crossing(inner_full)

    not_blocked_crosses = has_face_connected_crossing(outer_full)
    cut = not not_blocked_crosses

    if witness and not cut:
        verdict = "witness"
    elif cut and not witness:
        verdict = "cut"
    elif witness and cut:
        verdict = "inconsistent-witness-and-cut"
    else:
        verdict = "unresolved"

    wall_s = time.perf_counter() - t0
    cells_examined = int(xs.size * ys.size * headings)
    return {
        "door_width_m": door_width_m,
        "delta_mm": round(delta_m * 1000.0, 4),
        "headings": headings,
        "trans_term_mm": round(trans_m * 1000.0, 4),
        "rot_term_mm": round(rot_m * 1000.0, 4),
        "e_mm": round(err_m * 1000.0, 4),
        "e_mm_1dp": f"{err_m * 1000.0:.1f}",
        "center_clearance_mm": round(center_clearance_m * 1000.0, 4),
        "cells_examined": cells_examined,
        "grid_shape": [int(xs.size), int(ys.size), int(headings)],
        "witness": witness,
        "cut": cut,
        "verdict": verdict,
        "wall_s": round(wall_s, 4),
        "within_2s_budget": wall_s <= STAGE_BUDGET_S,
    }


def brute_force_door_truth(door_width_m: float) -> dict[str, Any]:
    """Independent 4x-finer brute-force rectangle-vs-thin-wall collision truth (zero use of e).

    Uses Delta_bf = 1.25 mm (finest 5 mm / 4) and 2,048 headings (512 * 4).
    Any path crossing the thin wall x = 0 must pass through x = 0 collision-free;
    we test BOTH every (y, psi) on the crossing plane x = 0 (at 1.25 mm x 2048 headings)
    AND a direct straight-corridor sweep across x in [-0.50, 0.50] at 1.25 mm spacing.
    """
    t0 = time.perf_counter()
    delta_bf = 0.005 / 4.0  # 1.25 mm
    headings_bf = 512 * 4  # 2,048 headings
    half_door = 0.5 * door_width_m

    ny_half = int(math.ceil(CORRIDOR_Y_HALF_M / delta_bf - 1e-12))
    ys = np.arange(-ny_half, ny_half + 1, dtype=np.float64) * delta_bf
    psis = np.arange(headings_bf, dtype=np.float64) * (2.0 * math.pi / float(headings_bf))

    # A point (0, y + t) lies in the rotated box B(0, y, psi) iff its local coordinates
    # (t*sin(psi), t*cos(psi)) satisfy |t*sin(psi)| <= a and |t*cos(psi)| <= b.
    # Hence the exact vertical chord of B(0, y, psi) on the thin wall x = 0 is
    # [y - y_half(psi), y + y_half(psi)] where
    #   y_half(psi) = min(a / |sin(psi)|, b / |cos(psi)|) >= b = 0.24 m,
    # and B(0, y, psi) avoids W+ U W- strictly iff |y| + y_half(psi) < half_door.
    sin_abs = np.abs(np.sin(psis))
    cos_abs = np.abs(np.cos(psis))
    y_half_chord = np.minimum(
        HALF_LEN_A / np.maximum(sin_abs, 1e-15),
        HALF_WID_B / np.maximum(cos_abs, 1e-15),
    )
    # Full 2D (ny, npsi) collision-free matrix at x = 0
    free_at_wall = (np.abs(ys)[:, None] + y_half_chord[None, :]) < half_door
    free_wall_cells = int(np.count_nonzero(free_at_wall))
    min_chord_width_m = float(2.0 * np.min(y_half_chord))

    # Also verify full x-sweep along y = 0, psi = 0 at 1.25 mm spacing when crossing is open
    nx_half = int(math.ceil(CORRIDOR_X_HALF_M / delta_bf - 1e-12))
    xs = np.arange(-nx_half, nx_half + 1, dtype=np.float64) * delta_bf
    xg = xs[:, None]
    yg = np.zeros_like(xg)
    straight_clearances = signed_clearance_slice(xg, yg, 0.0, half_door, reference_point_only=False)
    straight_passable = bool(np.all(straight_clearances > 0.0))

    passable = free_wall_cells > 0 and straight_passable
    # If free_wall_cells == 0, NO orientation/lateral offset can cross x = 0 without colliding.
    assert (free_wall_cells > 0) == passable
    wall_s = time.perf_counter() - t0
    return {
        "door_width_m": door_width_m,
        "delta_bf_mm": round(delta_bf * 1000.0, 4),
        "headings_bf": headings_bf,
        "wall_plane_cells_tested": int(ys.size * psis.size),
        "wall_plane_free_cells": free_wall_cells,
        "min_box_chord_width_at_wall_m": round(min_chord_width_m, 6),
        "straight_corridor_min_clearance_mm": round(float(np.min(straight_clearances)) * 1000.0, 4),
        "passable": passable,
        "wall_s": round(wall_s, 4),
    }


def compute_near_fit_share(default_e_m: float) -> dict[str, Any]:
    """Exact analytic area share of (door, base) in [0.70, 0.90] x [0.45, 0.70] with |d - w| < 2e,
    cross-checked by 2000 x 2500 midpoint quadrature."""
    two_e = 2.0 * default_e_m
    d_lo, d_hi = 0.70, 0.90
    w_lo, w_hi = 0.45, 0.70
    # On [0.70, 0.90] x [0.45, 0.70], d >= w everywhere. Writing u = d - 0.70 in [0, 0.20]
    # and v = 0.70 - w in [0, 0.25], d - w = u + v < 2e is a right triangle of legs (2e, 2e)
    # since 2e < min(0.20, 0.25), giving exact area 2*e^2 and exact share 2*e^2 / (0.20 * 0.25).
    assert two_e < min(d_hi - d_lo, w_hi - w_lo)
    analytic_share = (2.0 * default_e_m * default_e_m) / ((d_hi - d_lo) * (w_hi - w_lo))

    d_grid = np.linspace(d_lo, d_hi, 2001)
    w_grid = np.linspace(w_lo, w_hi, 2501)
    dm = 0.5 * (d_grid[:-1] + d_grid[1:])
    wm = 0.5 * (w_grid[:-1] + w_grid[1:])
    diff = dm[:, None] - wm[None, :]
    unresolved_mask = (diff > -two_e) & (diff < two_e)
    quad_share = float(np.mean(unresolved_mask))
    assert abs(analytic_share - quad_share) < 1e-4, (
        f"analytic near-fit share {analytic_share} disagrees with quadrature {quad_share}"
    )
    pos_near_fit = float(np.mean((diff >= 0.0) & (diff < two_e)))
    return {
        "default_2e_mm": round(two_e * 1000.0, 2),
        "door_range_m": [d_lo, d_hi],
        "base_range_m": [w_lo, w_hi],
        "share_analytic_exact": round(analytic_share, 6),
        "share_margin_under_2e_abs": round(analytic_share, 4),
        "share_positive_margin_under_2e": round(pos_near_fit, 4),
    }


def main() -> int:
    parser = argparse.ArgumentParser(description="Run PILOT-SKEL-03 (N14b-14) stage-7 doorway pilot.")
    parser.add_argument(
        "--mutant",
        choices=["none", "mutant-a", "mutant-b"],
        default="none",
        help="Optional negative-control mutant",
    )
    parser.add_argument("--out", type=Path, required=True, help="Output canonical JSON receipt path")
    parser.add_argument("--ndjson", type=Path, default=None, help="Optional NDJSON log path")
    args = parser.parse_args()

    repo_root = Path(__file__).resolve().parents[2]
    protocol_path = repo_root / PROTOCOL_REL
    protocol_blake3 = compute_blake3_hex(protocol_path)
    script_blake3 = compute_blake3_hex(Path(__file__).resolve())

    # Exact rational hand checks
    half_diag_sq = Fraction(32, 100) ** 2 + Fraction(24, 100) ** 2
    assert half_diag_sq == Fraction(4, 25)  # (0.40)^2 == 0.16 exact
    c_pass_rat = (Fraction(54, 100) - Fraction(48, 100)) / 2  # 3/100 = 0.030 m
    c_fail_rat = (Fraction(46, 100) - Fraction(48, 100)) / 2  # -1/100 = -0.010 m

    # 1. Independent 4x-finer brute-force ground truth
    truths = {d["name"]: brute_force_door_truth(d["width_m"]) for d in DOORS}

    # 2. All 6 (door, lattice) cells
    rows: list[dict[str, Any]] = []
    ndjson_events: list[dict[str, Any]] = []
    falsifier_violations: list[dict[str, Any]] = []

    for lat in LATTICES:
        for door in DOORS:
            res = evaluate_lattice(door["width_m"], lat["delta_m"], lat["headings"], args.mutant)
            truth = truths[door["name"]]["passable"]
            predicted = lat[door["key"]]
            matches_hand = res["verdict"] == predicted

            # Falsifier check: witness on 0.46 m, cut on 0.54 m, or inconsistent witness+cut
            is_inconsistent = bool(res["witness"] and res["cut"])
            is_false_witness = (not truth) and bool(res["witness"])
            is_false_cut = truth and bool(res["cut"])
            if is_inconsistent or is_false_witness or is_false_cut:
                reason = (
                    "inconsistent-witness-and-cut"
                    if is_inconsistent
                    else ("false-witness" if is_false_witness else "false-cut")
                )
                falsifier_violations.append(
                    {
                        "door": door["name"],
                        "door_width_m": door["width_m"],
                        "lattice": lat["name"],
                        "verdict": res["verdict"],
                        "brute_force_passable": truth,
                        "reason": reason,
                    }
                )

            row = {
                "door": door["name"],
                "lattice": lat["name"],
                "predicted": predicted,
                "verdict": res["verdict"],
                "matches_hand_table": matches_hand,
                "brute_force_passable": truth,
                "expected_e_mm": lat["expected_e_mm"],
                **res,
            }
            rows.append(row)
            ndjson_events.append(
                {
                    "event": "cell",
                    "pilot_id": PILOT_ID,
                    "bead": BEAD_ID,
                    "mutant": args.mutant,
                    "door": door["name"],
                    "door_width_m": door["width_m"],
                    "lattice": lat["name"],
                    "predicted": predicted,
                    "answer": res["verdict"],
                    "brute_force_passable": truth,
                    "e_mm": res["e_mm"],
                    "cells_examined": res["cells_examined"],
                    "wall_s": res["wall_s"],
                }
            )

    unresolved_per_lattice: dict[str, str] = {}
    for lat in LATTICES:
        lat_rows = [r for r in rows if r["lattice"] == lat["name"]]
        unres = sum(1 for r in lat_rows if r["verdict"] == "unresolved")
        unresolved_per_lattice[lat["name"]] = f"{unres}/{len(lat_rows)}"

    _, _, default_e_m = cell_error_terms_m(0.050, 32)
    near_fit = compute_near_fit_share(default_e_m)
    falsifier_holds = len(falsifier_violations) > 0
    all_six_match_hand = all(r["matches_hand_table"] for r in rows)

    summary_event = {
        "event": "summary",
        "pilot_id": PILOT_ID,
        "bead": BEAD_ID,
        "mutant": args.mutant,
        "protocol_blake3": f"blake3:{protocol_blake3}",
        "script_blake3": f"blake3:{script_blake3}",
        "falsifier_holds": falsifier_holds,
        "all_six_match_hand": all_six_match_hand,
        "unresolved_per_lattice": unresolved_per_lattice,
        "finest_max_wall_s": max(r["wall_s"] for r in rows if r["lattice"] == "finest"),
        "verdict": "falsifier-holds" if falsifier_holds else "falsifier-rejected",
    }
    ndjson_events.append(summary_event)

    receipt = {
        "schema": "frob.pilot.receipt/1",
        "pilot_id": PILOT_ID,
        "bead": BEAD_ID,
        "protocol_path": PROTOCOL_REL,
        "protocol_blake3": f"blake3:{protocol_blake3}",
        "script_path": "tools/pilots/stage7_doorway.py",
        "script_blake3": f"blake3:{script_blake3}",
        "mutant": args.mutant,
        "tool": {
            "python": platform.python_version(),
            "numpy": np.__version__,
            "scipy": scipy.__version__,
        },
        "hand_known_answers": {
            "half_diagonal_m": "0.40",
            "passable_center_clearance_m": f"{c_pass_rat.numerator}/{c_pass_rat.denominator}",
            "impassable_center_clearance_m": f"{c_fail_rat.numerator}/{c_fail_rat.denominator}",
            "e_default_mm": rows[0]["e_mm_1dp"],
            "e_medium_mm": rows[2]["e_mm_1dp"],
            "e_finest_mm": rows[4]["e_mm_1dp"],
            "rot_default_mm": f"{rows[0]['rot_term_mm']:.1f}",
            "rot_medium_mm": f"{rows[2]['rot_term_mm']:.1f}",
            "rot_finest_mm": f"{rows[4]['rot_term_mm']:.1f}",
        },
        "brute_force_truth": truths,
        "cells": rows,
        "all_six_match_hand": all_six_match_hand,
        "unresolved_per_lattice": unresolved_per_lattice,
        "near_fit_default_lattice": near_fit,
        "stage_budget_s": STAGE_BUDGET_S,
        "falsifier_violations": falsifier_violations,
        "falsifier_holds": falsifier_holds,
        "verdict": "falsifier-holds" if falsifier_holds else "falsifier-rejected",
        "ndjson_log": ndjson_events,
        "limits": [
            "No scene compiler (analytic thin wall at x = 0 directly, no compiled Habitat scene).",
            "No distance field or brick discretization (exact closed-form signed clearance).",
            "Zero field discretization error and zero registration error on paper.",
            "No articulated or multi-body footprint (rigid 0.48 m x 0.64 m box base only).",
            "Thin wall only (thick-wall right-angle corridor jamming is covered in mechanism tests).",
            "No rigid-body dynamics or contact physics.",
            "No production workspace code (frob-analyze stage 7 and .fclear deferred to N14b-12 and BD-233).",
        ],
    }

    args.out.parent.mkdir(parents=True, exist_ok=True)
    args.out.write_text(json.dumps(receipt, sort_keys=True, indent=2) + "\n", encoding="utf-8")

    if args.ndjson is not None:
        args.ndjson.parent.mkdir(parents=True, exist_ok=True)
        args.ndjson.write_text(
            "\n".join(json.dumps(ev, sort_keys=True, separators=(",", ":")) for ev in ndjson_events)
            + "\n",
            encoding="utf-8",
        )

    print(json.dumps(summary_event, sort_keys=True))
    if falsifier_holds:
        print(
            f"FALSIFIER HELD (mutant={args.mutant}): violations={json.dumps(falsifier_violations, sort_keys=True)}",
            file=sys.stderr,
        )
        return 2
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
