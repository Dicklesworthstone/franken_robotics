#!/usr/bin/env python3
"""PILOT-C-33 (N19b-25): Certified two-sided SE(2) clearance complexes pilot.

Standalone experiment outside the Cargo workspace evaluating exact polygon-to-polygon
clearance complexes across:
  1. Right-angle corridor ladder fixture (exact L <= 2*sqrt(2)*a vs scalar disc traps).
  2. Right-angle corridor rectangle fixture (KA-448: L <= 2*sqrt(2)*a - 2*b = 1.346 m; CX-193).
  3. Doorway sandwich fixture (KA-451 2e unresolved band & CX-194).
  4. Planted-wall single-cell outer-connectivity flip fixture.
  5. Hand-authored multi-room home floor plan evaluated at two resolutions
     (Delta = 50 mm / 32 headings; Delta = 12.5 mm / 128 headings) against a 4x-finer
     brute-force SE(2) exact polygon collision check.
  6. Near-fit margin share arithmetic & Monte Carlo cross-check (KA-449).
  7. Two negative-control mutants (omit_heading_term, omit_cell_error_e).
"""

from __future__ import annotations

import argparse
from collections import deque
import heapq
import json
import math
import platform
import random
import subprocess
import sys
from pathlib import Path
from typing import Any

import numpy as np
try:
    from scipy import ndimage as _scipy_ndimage
except ImportError:
    _scipy_ndimage = None

PILOT_ID = "PILOT-C-33"
BEAD_ID = "N19b-25"
PROTOCOL_REL = "docs/pilots/clearance-complexes.md"

DEFAULT_RESOLUTIONS: tuple[dict[str, Any], ...] = (
    {"name": "default", "delta_m": 0.050, "delta_mm": 50.0, "headings": 32},
    {"name": "fine", "delta_m": 0.0125, "delta_mm": 12.5, "headings": 128},
)


def compute_blake3_hex(path: Path) -> str:
    out = subprocess.check_output(["b3sum", "--no-names", str(path)], text=True, timeout=30).strip()
    if len(out) != 64:
        raise RuntimeError(f"unexpected b3sum digest for {path}: {out!r}")
    return out


def blake3_bytes_hex(payload: bytes) -> str:
    proc = subprocess.run(
        ["b3sum", "--no-names", "-"],
        input=payload,
        capture_output=True,
        check=True,
        timeout=30,
    )
    out = proc.stdout.decode("utf-8").strip()
    if len(out) != 64:
        raise RuntimeError(f"unexpected b3sum digest: {out!r}")
    return out


def cell_error_terms_m(
    delta_m: float,
    headings: int,
    rho_m: float,
    variant: str = "none",
) -> tuple[float, float, float]:
    """Return (trans_term, rot_term, total_e) in metres for cell edge Delta and H headings."""
    if variant == "omit_cell_error_e":
        return 0.0, 0.0, 0.0
    delta_psi = (2.0 * math.pi) / float(headings)
    trans = 0.5 * delta_m * math.sqrt(2.0)
    rot = 0.0 if variant == "omit_heading_term" else rho_m * (0.5 * delta_psi)
    return trans, rot, trans + rot


def footprint_rho_m(length_m: float, width_m: float) -> float:
    return 0.5 * math.hypot(length_m, width_m)


def rectangle_vertices(cx: float, cy: float, psi_rad: float, length_m: float, width_m: float) -> list[tuple[float, float]]:
    """Return oriented rectangle vertices around reference center (cx, cy); handles thin rod (width == 0)."""
    hl = 0.5 * length_m
    hw = 0.5 * width_m
    c = math.cos(psi_rad)
    s = math.sin(psi_rad)
    if hw == 0.0:
        local = [(-hl, 0.0), (hl, 0.0)]
    else:
        local = [(-hl, -hw), (hl, -hw), (hl, hw), (-hl, hw)]
    return [(cx + lx * c - ly * s, cy + lx * s + ly * c) for lx, ly in local]


def rect_box_vertices(xmin: float, ymin: float, xmax: float, ymax: float) -> list[tuple[float, float]]:
    return [(xmin, ymin), (xmax, ymin), (xmax, ymax), (xmin, ymax)]


def _point_to_segment_dist(px: float, py: float, ax: float, ay: float, bx: float, by: float) -> float:
    vx = bx - ax
    vy = by - ay
    denom = vx * vx + vy * vy
    if denom <= 0.0:
        return math.hypot(px - ax, py - ay)
    t = ((px - ax) * vx + (py - ay) * vy) / denom
    t = max(0.0, min(1.0, t))
    proj_x = ax + t * vx
    proj_y = ay + t * vy
    return math.hypot(px - proj_x, py - proj_y)


def _polygon_edges(poly: list[tuple[float, float]]) -> list[tuple[tuple[float, float], tuple[float, float]]]:
    n = len(poly)
    if n < 2:
        return []
    if n == 2:
        return [(poly[0], poly[1])]
    return [(poly[i], poly[(i + 1) % n]) for i in range(n)]


def signed_polygon_distance(
    poly_a: list[tuple[float, float]],
    poly_b: list[tuple[float, float]],
) -> float:
    """Exact signed Euclidean distance between two convex polygons (or 2-vertex segments).

    Positive when strictly separated; negative with exact minimum SAT penetration depth when overlapping.
    """
    edges_a = _polygon_edges(poly_a)
    edges_b = _polygon_edges(poly_b)

    axes: list[tuple[float, float]] = []
    for p0, p1 in edges_a + edges_b:
        ex = p1[0] - p0[0]
        ey = p1[1] - p0[1]
        norm = math.hypot(ex, ey)
        if norm > 1e-15:
            axes.append((-ey / norm, ex / norm))

    min_overlap = math.inf
    separated = False
    for nx, ny in axes:
        proj_a = [x * nx + y * ny for x, y in poly_a]
        proj_b = [x * nx + y * ny for x, y in poly_b]
        a_lo, a_hi = min(proj_a), max(proj_a)
        b_lo, b_hi = min(proj_b), max(proj_b)
        overlap = min(a_hi - b_lo, b_hi - a_lo)
        if overlap < 0.0:
            separated = True
            break
        if overlap < min_overlap:
            min_overlap = overlap

    if not separated:
        return -min_overlap if math.isfinite(min_overlap) else 0.0

    best_dist = math.inf
    for px, py in poly_a:
        for (ax, ay), (bx, by) in edges_b:
            best_dist = min(best_dist, _point_to_segment_dist(px, py, ax, ay, bx, by))
    for px, py in poly_b:
        for (ax, ay), (bx, by) in edges_a:
            best_dist = min(best_dist, _point_to_segment_dist(px, py, ax, ay, bx, by))
    return best_dist


def grid_clearance_against_rects(
    xs: np.ndarray,
    ys: np.ndarray,
    psi_rad: float,
    length_m: float,
    width_m: float,
    obstacles: list[tuple[float, float, float, float]],
) -> np.ndarray:
    """Exact vectorized signed clearance of oriented rectangle/rod across 2D centers against AABB obstacles."""
    cx, cy = np.meshgrid(xs, ys, indexing="ij")
    c = math.cos(psi_rad)
    s = math.sin(psi_rad)
    hl = 0.5 * length_m
    hw = 0.5 * width_m
    ac = abs(c)
    as_ = abs(s)

    if hw == 0.0:
        local_verts = [(-hl, 0.0), (hl, 0.0)]
    else:
        local_verts = [(-hl, -hw), (hl, -hw), (hl, hw), (-hl, hw)]

    out = np.full(cx.shape, np.inf, dtype=np.float64)
    for xmin, ymin, xmax, ymax in obstacles:
        box_cx = 0.5 * (xmin + xmax)
        box_cy = 0.5 * (ymin + ymax)
        box_hx = 0.5 * (xmax - xmin)
        box_hy = 0.5 * (ymax - ymin)

        rx = hl * ac + hw * as_
        ry = hl * as_ + hw * ac
        ox = np.minimum((cx + rx) - xmin, xmax - (cx - rx))
        oy = np.minimum((cy + ry) - ymin, ymax - (cy - ry))

        dx = box_cx - cx
        dy = box_cy - cy
        bu = dx * c + dy * s
        bv = -dx * s + dy * c
        ru_box = box_hx * ac + box_hy * as_
        rv_box = box_hx * as_ + box_hy * ac
        ou = np.minimum((bu + ru_box) - (-hl), hl - (bu - ru_box))
        ov = np.minimum((bv + rv_box) - (-hw), hw - (bv - rv_box))

        # Separated Euclidean distance when any SAT axis shows gap < 0
        min_sat = np.minimum(np.minimum(ox, oy), np.minimum(ou, ov))
        obs_signed = np.where(min_sat >= 0.0, -min_sat, np.inf)

        sep_mask = min_sat < 0.0
        if np.any(sep_mask):
            d_sep = np.full(cx.shape, np.inf, dtype=np.float64)
            # 1) Distance from robot corners to AABB
            for lx, ly in local_verts:
                vx = cx + (lx * c - ly * s)
                vy = cy + (lx * s + ly * c)
                gx = np.maximum(np.maximum(xmin - vx, 0.0), vx - xmax)
                gy = np.maximum(np.maximum(ymin - vy, 0.0), vy - ymax)
                d_sep = np.minimum(d_sep, np.hypot(gx, gy))
            # 2) Distance from AABB corners to robot body (and thin-rod segment projection)
            for ox_corner, oy_corner in (
                (xmin, ymin),
                (xmax, ymin),
                (xmax, ymax),
                (xmin, ymax),
            ):
                wdx = ox_corner - cx
                wdy = oy_corner - cy
                u = wdx * c + wdy * s
                v = -wdx * s + wdy * c
                du = np.maximum(np.abs(u) - hl, 0.0)
                dv = np.maximum(np.abs(v) - hw, 0.0)
                d_sep = np.minimum(d_sep, np.hypot(du, dv))
            obs_signed = np.where(sep_mask, d_sep, obs_signed)

        out = np.minimum(out, obs_signed)
    return out


def _periodic_6_connected_reachable_numpy(
    mask_3d: np.ndarray,
    starts: list[tuple[int, int, int]],
    goals: list[tuple[int, int, int]],
) -> bool:
    """Pure-NumPy vectorized bidirectional 6-connected periodic-psi reachability fallback."""
    nx, ny, nh = mask_3d.shape
    stride_x = ny * nh
    valid_starts = [
        (ix * ny + iy) * nh + ik
        for ix, iy, ik in starts
        if 0 <= ix < nx and 0 <= iy < ny and 0 <= ik < nh and bool(mask_3d[ix, iy, ik])
    ]
    if not valid_starts:
        return False
    valid_goals = [
        (ix * ny + iy) * nh + ik
        for ix, iy, ik in goals
        if 0 <= ix < nx and 0 <= iy < ny and 0 <= ik < nh and bool(mask_3d[ix, iy, ik])
    ]
    if not valid_goals:
        return False
    front_f = np.unique(np.array(valid_starts, dtype=np.intp))
    front_b = np.unique(np.array(valid_goals, dtype=np.intp))
    if np.intersect1d(front_f, front_b).size > 0:
        return True

    mask_flat = np.ascontiguousarray(mask_3d, dtype=bool).ravel()
    visited = np.zeros(mask_flat.size, dtype=np.int8)
    visited[front_f] = 1
    visited[front_b] = 2

    while front_f.size > 0 and front_b.size > 0:
        if front_f.size <= front_b.size:
            front = front_f
            my_tag = 1
            other_tag = 2
            expand_forward = True
        else:
            front = front_b
            my_tag = 2
            other_tag = 1
            expand_forward = False

        ix = front // stride_x
        rem = front - ix * stride_x
        iy = rem // nh
        ik = rem - iy * nh

        parts: list[np.ndarray] = []
        if nx > 1:
            m = ix > 0
            if np.any(m):
                parts.append(front[m] - stride_x)
            m = ix < (nx - 1)
            if np.any(m):
                parts.append(front[m] + stride_x)
        if ny > 1:
            m = iy > 0
            if np.any(m):
                parts.append(front[m] - nh)
            m = iy < (ny - 1)
            if np.any(m):
                parts.append(front[m] + nh)
        if nh > 1:
            parts.append(front + np.where(ik < (nh - 1), 1, 1 - nh).astype(np.intp))
            parts.append(front + np.where(ik > 0, -1, nh - 1).astype(np.intp))

        if not parts:
            nxt = np.empty(0, dtype=np.intp)
        else:
            nbrs = np.concatenate(parts)
            nbrs = nbrs[mask_flat[nbrs]]
            if nbrs.size == 0:
                nxt = np.empty(0, dtype=np.intp)
            else:
                v_n = visited[nbrs]
                if np.any(v_n == other_tag):
                    return True
                unvis = nbrs[v_n == 0]
                if unvis.size == 0:
                    nxt = np.empty(0, dtype=np.intp)
                else:
                    nxt = np.unique(unvis)
                    visited[nxt] = my_tag

        if expand_forward:
            front_f = nxt
        else:
            front_b = nxt

    return False


def _flood_fill_2d_4(ok_mask: np.ndarray, seeds: list[tuple[int, int]]) -> np.ndarray:
    """Pure-NumPy vectorized 2D 4-connected component flood fill from active seed coordinates."""
    nx, ny = ok_mask.shape
    comp = np.zeros((nx, ny), dtype=bool)
    valid = [
        ix * ny + iy
        for ix, iy in seeds
        if 0 <= ix < nx and 0 <= iy < ny and bool(ok_mask[ix, iy])
    ]
    if not valid:
        return comp
    mask_flat = np.ascontiguousarray(ok_mask, dtype=bool).ravel()
    vis_flat = comp.ravel()
    front = np.unique(np.array(valid, dtype=np.intp))
    vis_flat[front] = True

    while front.size > 0:
        ix = front // ny
        iy = front - ix * ny
        parts: list[np.ndarray] = []
        if nx > 1:
            m = ix > 0
            if np.any(m):
                parts.append(front[m] - ny)
            m = ix < (nx - 1)
            if np.any(m):
                parts.append(front[m] + ny)
        if ny > 1:
            m = iy > 0
            if np.any(m):
                parts.append(front[m] - 1)
            m = iy < (ny - 1)
            if np.any(m):
                parts.append(front[m] + 1)
        if not parts:
            break
        nbrs = np.concatenate(parts)
        nbrs = nbrs[mask_flat[nbrs] & (~vis_flat[nbrs])]
        if nbrs.size == 0:
            break
        front = np.unique(nbrs)
        vis_flat[front] = True

    return comp


def _binary_dilation_4(mask: np.ndarray) -> np.ndarray:
    """Exact pure-NumPy 2D 4-neighbor binary dilation."""
    out = mask.copy()
    if mask.shape[0] > 1:
        out[1:, :] |= mask[:-1, :]
        out[:-1, :] |= mask[1:, :]
    if mask.shape[1] > 1:
        out[:, 1:] |= mask[:, :-1]
        out[:, :-1] |= mask[:, 1:]
    return out


def periodic_6_connected_reachable(
    mask_3d: np.ndarray,
    starts: list[tuple[int, int, int]],
    goals: list[tuple[int, int, int]],
) -> bool:
    """Periodic-psi 6-neighbour connectivity from any active start cell to any active goal cell."""
    if _scipy_ndimage is None:
        return _periodic_6_connected_reachable_numpy(mask_3d, starts, goals)
    nx, ny, nh = mask_3d.shape
    struct = np.zeros((3, 3, 3), dtype=bool)
    struct[1, 1, 1] = True
    struct[0, 1, 1] = struct[2, 1, 1] = True
    struct[1, 0, 1] = struct[1, 2, 1] = True
    struct[1, 1, 0] = struct[1, 1, 2] = True

    labeled, num_feat = _scipy_ndimage.label(mask_3d, structure=struct)
    if num_feat == 0:
        return False

    # Stitch periodic boundary k=0 <-> k=nh-1 using disjoint-set union
    parent = list(range(num_feat + 1))

    def find(x: int) -> int:
        while parent[x] != x:
            parent[x] = parent[parent[x]]
            x = parent[x]
        return x

    def union(a: int, b: int) -> None:
        ra, rb = find(a), find(b)
        if ra != rb:
            parent[rb] = ra

    if nh > 1:
        wrap_mask = (labeled[:, :, 0] > 0) & (labeled[:, :, -1] > 0)
        if np.any(wrap_mask):
            l0 = labeled[:, :, 0][wrap_mask]
            l1 = labeled[:, :, -1][wrap_mask]
            for a, b in zip(l0.tolist(), l1.tolist()):
                if a != b:
                    union(a, b)

    start_roots = {
        find(int(labeled[ix, iy, ik]))
        for ix, iy, ik in starts
        if 0 <= ix < nx and 0 <= iy < ny and 0 <= ik < nh and labeled[ix, iy, ik] > 0
    }
    if not start_roots:
        return False
    for ix, iy, ik in goals:
        if 0 <= ix < nx and 0 <= iy < ny and 0 <= ik < nh:
            lbl = int(labeled[ix, iy, ik])
            if lbl > 0 and find(lbl) in start_roots:
                return True
    return False


def _closest_index(arr: np.ndarray, val: float) -> int:
    return int(np.argmin(np.abs(arr - val)))


def _grid_count(span: float, delta_m: float) -> int:
    """Grid cell count covering [min, max] so every in-bounds point lies within delta_m/2 of a cell center."""
    return max(1, int(math.ceil(span / delta_m - 1e-12)))


def _pose_to_indices(
    bounds: tuple[float, float, float, float],
    delta_m: float,
    headings: int,
    pose: tuple[float, float, float | None],
) -> list[tuple[int, int, int]]:
    xmin, ymin, xmax, ymax = bounds
    nx = _grid_count(xmax - xmin, delta_m)
    ny = _grid_count(ymax - ymin, delta_m)
    ix = max(0, min(nx - 1, int(math.floor((pose[0] - xmin) / delta_m))))
    iy = max(0, min(ny - 1, int(math.floor((pose[1] - ymin) / delta_m))))
    if pose[2] is None:
        return [(ix, iy, ik) for ik in range(headings)]
    dpsi = (2.0 * math.pi) / float(headings)
    psi = pose[2] % (2.0 * math.pi)
    ik = int(math.floor(psi / dpsi)) % headings
    return [(ix, iy, ik)]


def build_clearance_grid(
    bounds: tuple[float, float, float, float],
    delta_m: float,
    headings: int,
    length_m: float,
    width_m: float,
    obstacles: list[tuple[float, float, float, float]],
) -> tuple[np.ndarray, np.ndarray, np.ndarray, np.ndarray]:
    xmin, ymin, xmax, ymax = bounds
    nx = _grid_count(xmax - xmin, delta_m)
    ny = _grid_count(ymax - ymin, delta_m)
    xs = xmin + (np.arange(nx, dtype=np.float64) + 0.5) * delta_m
    ys = ymin + (np.arange(ny, dtype=np.float64) + 0.5) * delta_m
    dpsi = (2.0 * math.pi) / float(headings)
    psis = (np.arange(headings, dtype=np.float64) + 0.5) * dpsi
    c_grid = np.empty((nx, ny, headings), dtype=np.float64)
    for k, psi in enumerate(psis.tolist()):
        c_grid[:, :, k] = grid_clearance_against_rects(xs, ys, psi, length_m, width_m, obstacles)
    return xs, ys, psis, c_grid


def classify_fixture(
    *,
    bounds: tuple[float, float, float, float],
    delta_m: float,
    headings: int,
    length_m: float,
    width_m: float,
    obstacles: list[tuple[float, float, float, float]],
    start: tuple[float, float, float | None],
    goal: tuple[float, float, float | None],
    variant: str = "none",
) -> dict[str, Any]:
    rho_m = footprint_rho_m(length_m, width_m)
    trans_e, rot_e, band_e = cell_error_terms_m(delta_m, headings, rho_m, variant=variant)
    xs, ys, psis, c_grid = build_clearance_grid(bounds, delta_m, headings, length_m, width_m, obstacles)

    inner = (c_grid - band_e) > 0.0
    outer = (c_grid + band_e) > 0.0
    starts = _pose_to_indices(bounds, delta_m, headings, start)
    goals = _pose_to_indices(bounds, delta_m, headings, goal)

    has_witness = periodic_6_connected_reachable(inner, starts, goals)
    has_outer = periodic_6_connected_reachable(outer, starts, goals)
    if has_witness:
        verdict = "witness"
    elif not has_outer:
        verdict = "cut"
    else:
        verdict = "unresolved"

    return {
        "verdict": verdict,
        "rho_m": rho_m,
        "trans_e_m": trans_e,
        "rot_e_m": rot_e,
        "band_e_m": band_e,
        "inner_cells": int(np.count_nonzero(inner)),
        "outer_cells": int(np.count_nonzero(outer)),
        "total_cells": int(c_grid.size),
        "xs": xs,
        "ys": ys,
        "psis": psis,
        "inner": inner,
        "outer": outer,
        "starts": starts,
        "goals": goals,
    }


def _point_to_aabb_dist(px: float, py: float, box: tuple[float, float, float, float]) -> float:
    """Exact scalar Euclidean distance from (px, py) to closed AABB (negative if strictly inside)."""
    ox0, oy0, ox1, oy1 = box
    if ox0 <= px <= ox1 and oy0 <= py <= oy1:
        return -min(px - ox0, ox1 - px, py - oy0, oy1 - py)
    gx = max(ox0 - px, 0.0, px - ox1)
    gy = max(oy0 - py, 0.0, py - oy1)
    return math.hypot(gx, gy)


def verify_2d_inscribed_disc_cut(
    *,
    xs: np.ndarray,
    ys: np.ndarray,
    obstacles: list[tuple[float, float, float, float]],
    length_m: float,
    width_m: float,
    start_xy: list[tuple[int, int]],
    goal_xy: list[tuple[int, int]],
    ok_mask: np.ndarray,
    margin_eps: float = 1e-12,
) -> dict[str, Any] | None:
    """Independently verify that 2D inscribed-disc cells separate starts from goals on the 4x grid.

    Every oriented L x W rectangle contains the closed disc of radius r_in = 0.5 * min(L, W)
    around its centre for every heading psi. Any 6-connected SE(2) grid path projects to a
    4-connected walk in (ix, iy). If no 4-connected component of `ok_mask` contains both a start
    and a goal, and every 4-neighbor barrier cell bordering the isolated side has exact scalar
    Euclidean distance <= r_in - margin_eps to some obstacle, no collision-free path exists on
    the 4x SE(2) grid.
    """
    r_in = 0.5 * min(length_m, width_m)
    if r_in <= margin_eps or not obstacles or not start_xy or not goal_xy:
        return None
    if ok_mask.ndim != 2:
        return None
    nx, ny = ok_mask.shape
    if xs.shape != (nx,) or ys.shape != (ny,):
        return None
    if any(not (0 <= ix < nx and 0 <= iy < ny) for ix, iy in start_xy) or any(
        not (0 <= ix < nx and 0 <= iy < ny) for ix, iy in goal_xy
    ):
        return None
    struct = np.array([[0, 1, 0], [1, 1, 1], [0, 1, 0]], dtype=bool)
    if _scipy_ndimage is not None:
        labeled, _ = _scipy_ndimage.label(ok_mask, structure=struct)
        start_labels = {int(labeled[ix, iy]) for ix, iy in start_xy if labeled[ix, iy] > 0}
        goal_labels = {int(labeled[ix, iy]) for ix, iy in goal_xy if labeled[ix, iy] > 0}
        if start_labels & goal_labels:
            return None
        start_comp: np.ndarray | None = None
    else:
        labeled = None
        start_labels = set()
        goal_labels = set()
        start_comp = _flood_fill_2d_4(ok_mask, start_xy)
        if any(bool(start_comp[ix, iy]) for ix, iy in goal_xy):
            return None

    # Independently verify blocked endpoints if any start/goal cell lies outside ok_mask.
    for group_name, pts in (("start", start_xy), ("goal", goal_xy)):
        if all(not ok_mask[ix, iy] for ix, iy in pts):
            worst = -math.inf
            for ix, iy in pts:
                d_min = min(_point_to_aabb_dist(float(xs[ix]), float(ys[iy]), ob) for ob in obstacles)
                if d_min > r_in - margin_eps:
                    return None
                worst = max(worst, d_min - r_in)
            return {
                "kind": "inscribed_disc_2d_cut",
                "side": group_name,
                "r_inscribed_m": round(r_in, 9),
                "component_cells": 0,
                "barrier_cells": len(pts),
                "max_barrier_clearance_m": round(worst, 9),
                "margin_eps_m": margin_eps,
            }

    # Pick the smaller isolated side so scalar barrier checking stays minimal and exhaustive.
    if labeled is not None:
        start_comp = np.isin(labeled, list(start_labels))
        goal_comp = np.isin(labeled, list(goal_labels))
    else:
        if start_comp is None:
            return None
        goal_comp = _flood_fill_2d_4(ok_mask, goal_xy)
    start_count = int(np.count_nonzero(start_comp))
    goal_count = int(np.count_nonzero(goal_comp))
    if goal_count <= start_count:
        side = "goal"
        comp_mask = goal_comp
        comp_count = goal_count
        side_pts = goal_xy
        other_pts = start_xy
    else:
        side = "start"
        comp_mask = start_comp
        comp_count = start_count
        side_pts = start_xy
        other_pts = goal_xy

    if any(bool(comp_mask[ix, iy]) for ix, iy in other_pts):
        return None

    if _scipy_ndimage is not None:
        dilated = _scipy_ndimage.binary_dilation(comp_mask, structure=struct)
    else:
        dilated = _binary_dilation_4(comp_mask)
    barrier_mask = dilated & (~comp_mask)
    for ix, iy in side_pts:
        if not ok_mask[ix, iy]:
            barrier_mask[ix, iy] = True
    bx_idx, by_idx = np.nonzero(barrier_mask)
    if len(bx_idx) == 0:
        return None

    worst_clearance = -math.inf
    for ix_np, iy_np in zip(bx_idx.tolist(), by_idx.tolist()):
        px = float(xs[ix_np])
        py = float(ys[iy_np])
        d_min = min(_point_to_aabb_dist(px, py, ob) for ob in obstacles)
        if d_min > r_in - margin_eps:
            return None
        margin = d_min - r_in
        if margin > worst_clearance:
            worst_clearance = margin

    return {
        "kind": "inscribed_disc_2d_cut",
        "side": side,
        "r_inscribed_m": round(r_in, 9),
        "component_cells": comp_count,
        "barrier_cells": int(len(bx_idx)),
        "max_barrier_clearance_m": round(worst_clearance, 9),
        "margin_eps_m": margin_eps,
    }


def _heading_cycle_separated(
    headings: int,
    start_ks: set[int],
    goal_ks: set[int],
    cut_ks: tuple[int, int],
) -> bool:
    """Return True iff removing `cut_ks` disconnects `start_ks` from `goal_ks` on C_headings."""
    k1, k2 = cut_ks
    if k1 == k2 or not (0 <= k1 < headings and 0 <= k2 < headings):
        return False
    blocked = {k1, k2}
    if (start_ks & blocked) or (goal_ks & blocked) or (start_ks & goal_ks):
        return False
    seen = set(start_ks)
    q = deque(start_ks)
    while q:
        cur = q.popleft()
        for nxt in ((cur + 1) % headings, (cur - 1) % headings):
            if nxt in blocked or nxt in seen:
                continue
            if nxt in goal_ks:
                return False
            seen.add(nxt)
            q.append(nxt)
    return True


def verify_4x_heading_slice_cut(
    *,
    xs: np.ndarray,
    ys: np.ndarray,
    bf_delta_m: float,
    bf_headings: int,
    obstacles: list[tuple[float, float, float, float]],
    length_m: float,
    width_m: float,
    start_ks: set[int],
    goal_ks: set[int],
    k1: int,
    k2: int,
    margin_eps: float = 1e-12,
) -> dict[str, Any] | None:
    """Independently verify that two exact 4x heading slices have zero free cells and separate S^1.

    Every 6-connected SE(2) grid move changes ik by at most +-1 mod bf_headings. If removing
    {k1, k2} disconnects start heading indices from goal heading indices on the heading cycle
    AND every single (ix, iy) cell in slices k1 and k2 strictly penetrates at least one obstacle
    by >= margin_eps (verified both by an independent 4-axis SAT mask over all nx*ny cells and
    by scalar signed_polygon_distance at the maximum-clearance cell), no path exists on the 4x grid.
    """
    if not obstacles or not _heading_cycle_separated(bf_headings, start_ks, goal_ks, (k1, k2)):
        return None
    dpsi = (2.0 * math.pi) / float(bf_headings)
    hl = 0.5 * length_m
    hw = 0.5 * width_m
    obs_polys = [rect_box_vertices(*ob) for ob in obstacles]
    cx, cy = np.meshgrid(xs, ys, indexing="ij")
    if cx.size == 0:
        return None
    trans_4x = 0.5 * bf_delta_m * math.sqrt(2.0)

    slice_reports = []
    for k in (k1, k2):
        psi = (k + 0.5) * dpsi
        c = math.cos(psi)
        s = math.sin(psi)
        ac = abs(c)
        as_ = abs(s)
        rx = hl * ac + hw * as_
        ry = hl * as_ + hw * ac

        # Independent strict penetration depth over all (ix, iy) cells via direct 4-axis SAT.
        max_pen = np.full(cx.shape, -np.inf, dtype=np.float64)
        for ox0, oy0, ox1, oy1 in obstacles:
            bcx = 0.5 * (ox0 + ox1)
            bcy = 0.5 * (oy0 + oy1)
            bhx = 0.5 * (ox1 - ox0)
            bhy = 0.5 * (oy1 - oy0)
            dx = np.abs(bcx - cx)
            dy = np.abs(bcy - cy)
            ox = (rx + bhx) - dx
            oy = (ry + bhy) - dy
            sdx = bcx - cx
            sdy = bcy - cy
            bu = np.abs(sdx * c + sdy * s)
            bv = np.abs(-sdx * s + sdy * c)
            ou = (hl + bhx * ac + bhy * as_) - bu
            ov = (hw + bhx * as_ + bhy * ac) - bv
            pen = np.minimum(np.minimum(ox, oy), np.minimum(ou, ov))
            max_pen = np.maximum(max_pen, pen)

        min_pen = float(np.min(max_pen))
        if min_pen < margin_eps:
            return None

        # Cross-check the least-penetrating cell using pure-Python scalar signed_polygon_distance.
        flat_idx = int(np.argmin(max_pen))
        ix_w, iy_w = divmod(flat_idx, cx.shape[1])
        poly = rectangle_vertices(float(xs[ix_w]), float(ys[iy_w]), psi, length_m, width_m)
        scalar_c = min(signed_polygon_distance(poly, op) for op in obs_polys)
        if scalar_c > -margin_eps or abs(scalar_c - (-min_pen)) > 1e-10:
            return None

        slice_reports.append(
            {
                "heading_index": int(k),
                "psi_rad": round(psi, 9),
                "cells_checked": int(cx.size),
                "max_clearance_m": round(scalar_c, 9),
                "continuous_xy_margin_m": round(scalar_c + trans_4x, 9),
                "worst_cell": [int(ix_w), int(iy_w)],
            }
        )

    return {
        "kind": "empty_heading_slices_4x_cut",
        "bf_headings": int(bf_headings),
        "slices": slice_reports,
        "margin_eps_m": margin_eps,
    }


def _find_heading_slice_cut(
    *,
    xs: np.ndarray,
    ys: np.ndarray,
    bf_delta_m: float,
    bf_headings: int,
    obstacles: list[tuple[float, float, float, float]],
    length_m: float,
    width_m: float,
    starts: list[tuple[int, int, int]],
    goals: list[tuple[int, int, int]],
    margin_eps: float = 1e-12,
) -> dict[str, Any] | None:
    """Search cyclic heading gaps between starts and goals for two empty 4x heading slices."""
    start_ks = {c[2] for c in starts}
    goal_ks = {c[2] for c in goals}
    if not start_ks or not goal_ks or (start_ks & goal_ks):
        return None
    # Collect maximal empty cyclic runs between start_ks and goal_ks (simple case: 2 arcs).
    if len(start_ks) != 1 or len(goal_ks) != 1:
        return None
    sk = next(iter(start_ks))
    gk = next(iter(goal_ks))
    fwd = [(sk + d) % bf_headings for d in range(1, (gk - sk) % bf_headings)]
    bwd = [(gk + d) % bf_headings for d in range(1, (sk - gk) % bf_headings)]
    if not fwd or not bwd:
        return None

    dpsi = (2.0 * math.pi) / float(bf_headings)

    def pick_empty(arc: list[int]) -> int | None:
        cands: list[int] = []
        for frac in (0.5, 0.25, 0.75, 0.125, 0.375, 0.625, 0.875):
            idx = arc[int(frac * len(arc))]
            if idx not in cands:
                cands.append(idx)
        for k in cands:
            psi = (k + 0.5) * dpsi
            g = grid_clearance_against_rects(xs, ys, psi, length_m, width_m, obstacles)
            if float(np.max(g)) <= -margin_eps:
                return k
        return None

    k1 = pick_empty(fwd)
    if k1 is None:
        return None
    k2 = pick_empty(bwd)
    if k2 is None:
        return None
    return verify_4x_heading_slice_cut(
        xs=xs,
        ys=ys,
        bf_delta_m=bf_delta_m,
        bf_headings=bf_headings,
        obstacles=obstacles,
        length_m=length_m,
        width_m=width_m,
        start_ks=start_ks,
        goal_ks=goal_ks,
        k1=k1,
        k2=k2,
        margin_eps=margin_eps,
    )


def lazy_brute_force_4x(
    *,
    bounds: tuple[float, float, float, float],
    delta_m: float,
    headings: int,
    length_m: float,
    width_m: float,
    obstacles: list[tuple[float, float, float, float]],
    start: tuple[float, float, float | None],
    goal: tuple[float, float, float | None],
    factor: int = 4,
    max_expansions: int = 400_000,
    use_exact_cuts: bool = True,
) -> dict[str, Any]:
    """Exact 4x-finer SE(2) grid collision search with independently verified exclusion proofs.

    Returns ``passable=True`` only when a collision-free 6-connected path is found on the 4x grid,
    ``passable=False`` only when non-reachability is proved (blocked endpoint, frontier exhaustion,
    independently verified 2D inscribed-disc cut, or independently verified empty heading-slice cut),
    and ``passable=None`` (``status="unknown"``, ``budget_exhausted=True``) if the expansion budget
    runs out with both frontiers still live and no verified exclusion.
    """
    bf_delta = delta_m / float(factor)
    bf_headings = headings * factor
    xmin, ymin, xmax, ymax = bounds
    nx = _grid_count(xmax - xmin, bf_delta)
    ny = _grid_count(ymax - ymin, bf_delta)
    xs = xmin + (np.arange(nx, dtype=np.float64) + 0.5) * bf_delta
    ys = ymin + (np.arange(ny, dtype=np.float64) + 0.5) * bf_delta
    dpsi = (2.0 * math.pi) / float(bf_headings)
    hl = 0.5 * length_m
    hw_body = 0.5 * width_m
    cos_sin = [(math.cos((k + 0.5) * dpsi), math.sin((k + 0.5) * dpsi)) for k in range(bf_headings)]
    # Precompute box parameters once for O(K_obs) scalar SAT collision checks (~2 us/pose).
    obs_meta = [
        (ox0, oy0, ox1, oy1, 0.5 * (ox0 + ox1), 0.5 * (oy0 + oy1), 0.5 * (ox1 - ox0), 0.5 * (oy1 - oy0))
        for ox0, oy0, ox1, oy1 in obstacles
    ]
    pose_cache: dict[tuple[int, int, int], bool] = {}

    def is_free_cell(ix: int, iy: int, ik: int) -> bool:
        key = (ix, iy, ik)
        cached = pose_cache.get(key)
        if cached is not None:
            return cached
        px = float(xs[ix])
        py = float(ys[iy])
        c, s = cos_sin[ik]
        ac = abs(c)
        as_ = abs(s)
        rx = hl * ac + hw_body * as_
        ry = hl * as_ + hw_body * ac
        free = True
        for ox0, oy0, ox1, oy1, bcx, bcy, bhx, bhy in obs_meta:
            if px + rx < ox0 or px - rx > ox1 or py + ry < oy0 or py - ry > oy1:
                continue
            dx = bcx - px
            dy = bcy - py
            bu = dx * c + dy * s
            bv = -dx * s + dy * c
            ru_b = bhx * ac + bhy * as_
            rv_b = bhx * as_ + bhy * ac
            if (bu + ru_b >= -hl and bu - ru_b <= hl) and (bv + rv_b >= -hw_body and bv - rv_b <= hw_body):
                free = False
                break
        pose_cache[key] = free
        return free

    starts = [c for c in _pose_to_indices(bounds, bf_delta, bf_headings, start) if is_free_cell(*c)]
    goals = [c for c in _pose_to_indices(bounds, bf_delta, bf_headings, goal) if is_free_cell(*c)]
    if not starts or not goals:
        return {
            "passable": False,
            "status": "impassable",
            "method": "blocked_endpoint",
            "visited_states": 0,
            "expansions": 0,
            "bf_delta_m": bf_delta,
            "bf_headings": bf_headings,
            "budget_exhausted": False,
            "exclusion_verified": True,
            "exclusion_certificate": {
                "kind": "blocked_endpoint",
                "free_starts": len(starts),
                "free_goals": len(goals),
            },
        }

    start_set = set(starts)
    goal_set = set(goals)
    if start_set & goal_set:
        return {
            "passable": True,
            "status": "passable",
            "method": "trivial_overlap",
            "visited_states": 1,
            "expansions": 0,
            "bf_delta_m": bf_delta,
            "bf_headings": bf_headings,
            "budget_exhausted": False,
            "exclusion_verified": False,
        }

    # Precompute 2D Euclidean free mask (inscribed disc of radius 0.5 * min(L, W) must clear walls).
    # Use an outward-safe tolerance (-1e-12 m) so `min_xy_ok` is a strict superset of free poses.
    margin_eps = 1e-12
    r_inscribed = 0.5 * min(length_m, width_m)
    min_xy_ok = np.ones((nx, ny), dtype=bool)
    if r_inscribed > margin_eps:
        cx_arr, cy_arr = np.meshgrid(xs, ys, indexing="ij")
        for ox0, oy0, ox1, oy1 in obstacles:
            gx = np.maximum(np.maximum(ox0 - cx_arr, 0.0), cx_arr - ox1)
            gy = np.maximum(np.maximum(oy0 - cy_arr, 0.0), cy_arr - oy1)
            inside = (cx_arr >= ox0) & (cx_arr <= ox1) & (cy_arr >= oy0) & (cy_arr <= oy1)
            d_pt = np.where(inside, -1.0, np.hypot(gx, gy))
            min_xy_ok &= d_pt > (r_inscribed - margin_eps)
        if use_exact_cuts:
            start_xy = sorted({(c[0], c[1]) for c in starts})
            goal_xy = sorted({(c[0], c[1]) for c in goals})
            cert_2d = verify_2d_inscribed_disc_cut(
                xs=xs,
                ys=ys,
                obstacles=obstacles,
                length_m=length_m,
                width_m=width_m,
                start_xy=start_xy,
                goal_xy=goal_xy,
                ok_mask=min_xy_ok,
                margin_eps=margin_eps,
            )
            if cert_2d is not None:
                return {
                    "passable": False,
                    "status": "impassable",
                    "method": "exact_2d_inscribed_disc_cut",
                    "visited_states": 0,
                    "expansions": 0,
                    "bf_delta_m": bf_delta,
                    "bf_headings": bf_headings,
                    "budget_exhausted": False,
                    "exclusion_verified": True,
                    "exclusion_certificate": cert_2d,
                }

    gx_mid = sum(c[0] for c in goals) / float(len(goals))
    gy_mid = sum(c[1] for c in goals) / float(len(goals))
    gk_ref = goals[0][2]
    sx_mid = sum(c[0] for c in starts) / float(len(starts))
    sy_mid = sum(c[1] for c in starts) / float(len(starts))
    sk_ref = starts[0][2]

    def heur(ix: int, iy: int, ik: int, tx: float, ty: float, tk: int) -> float:
        ang = abs(ik - tk)
        if ang > bf_headings // 2:
            ang = bf_headings - ang
        return abs(ix - tx) + abs(iy - ty) + float(ang)

    def step_frontier(
        pq: list[tuple[float, int, int, int, int]],
        visited: dict[tuple[int, int, int], int],
        other_visited: dict[tuple[int, int, int], int],
        tx: float,
        ty: float,
        tk: int,
    ) -> bool | None:
        if not pq:
            return False
        _, g, ix, iy, ik = heapq.heappop(pq)
        for nx_i, ny_i, nk_i in (
            (ix + 1, iy, ik),
            (ix - 1, iy, ik),
            (ix, iy + 1, ik),
            (ix, iy - 1, ik),
            (ix, iy, (ik + 1) % bf_headings),
            (ix, iy, (ik - 1) % bf_headings),
        ):
            if not (0 <= nx_i < nx and 0 <= ny_i < ny) or not min_xy_ok[nx_i, ny_i]:
                continue
            cand = (nx_i, ny_i, nk_i)
            if cand in visited:
                continue
            if not is_free_cell(nx_i, ny_i, nk_i):
                continue
            if cand in other_visited:
                return True
            ng = g + 1
            visited[cand] = ng
            h = heur(nx_i, ny_i, nk_i, tx, ty, tk)
            heapq.heappush(pq, (ng + 1.25 * h, ng, nx_i, ny_i, nk_i))
        return None

    vis_f: dict[tuple[int, int, int], int] = {c: 0 for c in starts}
    vis_b: dict[tuple[int, int, int], int] = {c: 0 for c in goals}
    pq_f: list[tuple[float, int, int, int, int]] = [
        (heur(c[0], c[1], c[2], gx_mid, gy_mid, gk_ref), 0, c[0], c[1], c[2]) for c in starts
    ]
    pq_b: list[tuple[float, int, int, int, int]] = [
        (heur(c[0], c[1], c[2], sx_mid, sy_mid, sk_ref), 0, c[0], c[1], c[2]) for c in goals
    ]
    heapq.heapify(pq_f)
    heapq.heapify(pq_b)

    probe_before_hslice = 25_000
    checked_hslice = False
    expansions = 0
    while pq_f and pq_b and expansions < max_expansions:
        # Always advance the smaller frontier (so small disconnected rooms empty immediately).
        if len(pq_b) <= len(pq_f):
            out = step_frontier(pq_b, vis_b, vis_f, sx_mid, sy_mid, sk_ref)
        else:
            out = step_frontier(pq_f, vis_f, vis_b, gx_mid, gy_mid, gk_ref)
        expansions += 1
        if out is True:
            return {
                "passable": True,
                "status": "passable",
                "method": "astar_path",
                "visited_states": len(vis_f) + len(vis_b),
                "expansions": expansions,
                "bf_delta_m": bf_delta,
                "bf_headings": bf_headings,
                "budget_exhausted": False,
                "exclusion_verified": False,
            }
        if not pq_f or not pq_b:
            return {
                "passable": False,
                "status": "impassable",
                "method": "astar_frontier_exhausted",
                "visited_states": len(vis_f) + len(vis_b),
                "expansions": expansions,
                "bf_delta_m": bf_delta,
                "bf_headings": bf_headings,
                "budget_exhausted": False,
                "exclusion_verified": True,
                "exclusion_certificate": {
                    "kind": "astar_frontier_exhausted",
                    "forward_visited": len(vis_f),
                    "backward_visited": len(vis_b),
                },
            }
        if use_exact_cuts and not checked_hslice and expansions == probe_before_hslice:
            checked_hslice = True
            cert_h = _find_heading_slice_cut(
                xs=xs,
                ys=ys,
                bf_delta_m=bf_delta,
                bf_headings=bf_headings,
                obstacles=obstacles,
                length_m=length_m,
                width_m=width_m,
                starts=starts,
                goals=goals,
                margin_eps=margin_eps,
            )
            if cert_h is not None:
                return {
                    "passable": False,
                    "status": "impassable",
                    "method": "exact_4x_heading_slice_cut",
                    "visited_states": len(vis_f) + len(vis_b),
                    "expansions": expansions,
                    "bf_delta_m": bf_delta,
                    "bf_headings": bf_headings,
                    "budget_exhausted": False,
                    "exclusion_verified": True,
                    "exclusion_certificate": cert_h,
                }

    return {
        "passable": None,
        "status": "unknown",
        "method": "budget_exhausted",
        "visited_states": len(vis_f) + len(vis_b),
        "expansions": expansions,
        "bf_delta_m": bf_delta,
        "bf_headings": bf_headings,
        "budget_exhausted": True,
        "exclusion_verified": False,
    }


def verify_witness_exact_collision_free(
    res: dict[str, Any],
    length_m: float,
    width_m: float,
    obstacles: list[tuple[float, float, float, float]],
) -> tuple[int, list[float] | None]:
    """Verify every cell in res['inner'] connected component against polygon collision."""
    inner = res["inner"]
    xs = res["xs"]
    ys = res["ys"]
    psis = res["psis"]
    obs_polys = [rect_box_vertices(*o) for o in obstacles]
    # Sample inner cells along any witness path (or BFS path from start to goal in inner)
    nx, ny, nh = inner.shape
    goals = set(res["goals"])
    q: deque[tuple[int, int, int]] = deque()
    parent: dict[tuple[int, int, int], tuple[int, int, int] | None] = {}
    for s in res["starts"]:
        if inner[s]:
            q.append(s)
            parent[s] = None
    found = None
    while q:
        cur = q.popleft()
        if cur in goals:
            found = cur
            break
        cx_i, cy_i, ck_i = cur
        for ncell in (
            (cx_i + 1, cy_i, ck_i),
            (cx_i - 1, cy_i, ck_i),
            (cx_i, cy_i + 1, ck_i),
            (cx_i, cy_i - 1, ck_i),
            (cx_i, cy_i, (ck_i + 1) % nh),
            (cx_i, cy_i, (ck_i - 1) % nh),
        ):
            if 0 <= ncell[0] < nx and 0 <= ncell[1] < ny and ncell not in parent and inner[ncell]:
                parent[ncell] = cur
                q.append(ncell)
    if found is None:
        return 0, None

    false_witnesses = 0
    bad_cfg = None
    delta_x = float(xs[1] - xs[0]) if len(xs) > 1 else 0.0
    delta_y = float(ys[1] - ys[0]) if len(ys) > 1 else 0.0
    delta_psi = (2.0 * math.pi) / float(nh)
    hx = 0.49 * delta_x
    hy = 0.49 * delta_y
    hp = 0.49 * delta_psi
    cur: tuple[int, int, int] | None = found
    while cur is not None:
        ix, iy, ik = cur
        cx0, cy0, psi0 = float(xs[ix]), float(ys[iy]), float(psis[ik])
        # Verify both cell center AND cell boundary extremes (all configurations inside cell must be free).
        sample_offsets = (
            (0.0, 0.0, 0.0),
            (-hx, -hy, -hp),
            (hx, -hy, -hp),
            (-hx, hy, -hp),
            (hx, hy, -hp),
            (-hx, -hy, hp),
            (hx, -hy, hp),
            (-hx, hy, hp),
            (hx, hy, hp),
        )
        for dx, dy, dp in sample_offsets:
            poly = rectangle_vertices(cx0 + dx, cy0 + dy, psi0 + dp, length_m, width_m)
            min_c = min(signed_polygon_distance(poly, ob) for ob in obs_polys)
            if min_c <= 0.0:
                false_witnesses += 1
                if bad_cfg is None:
                    bad_cfg = [cx0 + dx, cy0 + dy, psi0 + dp]
                break
        cur = parent[cur]
    return false_witnesses, bad_cfg


def corner_obstacles(a: float = 0.90) -> list[tuple[float, float, float, float]]:
    """90-degree right-angle corridor of width a: horizontal [-2.0..a, 0..a], vertical [0..a, 0..2.4]."""
    return [
        (-2.5, -0.6, 2.0, 0.0),       # bottom outer wall y <= 0
        (a, -0.6, 2.0, 2.8),          # right outer wall x >= a
        (-2.5, a, 0.0, 2.8),          # upper-left inner corner x <= 0, y >= a
    ]


def doorway_obstacles(d: float, wall_thickness: float = 0.04) -> list[tuple[float, float, float, float]]:
    ht = 0.5 * wall_thickness
    hd = 0.5 * d
    return [
        (-ht, hd, ht, 2.0),
        (-ht, -2.0, ht, -hd),
        (-1.2, 0.70, 1.2, 2.0),
        (-1.2, -2.0, 1.2, -0.70),
    ]


# Two-resolution single outer-complex gap-cell planted-wall specs (AC3).
# An asymmetric 90-degree corridor (a_h=0.90 m, a_v=0.84 m) places the rotating 1.30 m x 0.60 m
# rectangle's unique saddle bottleneck inside a single heading bin center. Extending a compact
# corner-tip plug from plant_open_m to plant_closed_m crosses c(q0) + e = 0 at exactly one
# reachable SE(2) cell (and its algebraically inseparable pi-rotation twin, since c(q)=c(q+pi)
# for every centered rectangle) at each registered lattice, flipping outer connectivity from
# connected (unresolved) to cut.
PLANTED_WALL_SPECS: tuple[dict[str, Any], ...] = (
    {
        "lattice": "default",
        "delta_m": 0.050,
        "headings": 32,
        "a_h_m": 0.90,
        "a_v_m": 0.84,
        "length_m": 1.30,
        "width_m": 0.60,
        "bounds": (-1.5, -0.05, 1.0, 2.0),
        "start": (-1.1, 0.45, 0.0),
        "goal": (0.45, 1.75, 0.5 * math.pi),
        "plant_open_m": 0.10942232,
        "plant_closed_m": 0.10945345,
    },
    {
        "lattice": "fine",
        "delta_m": 0.0125,
        "headings": 128,
        "a_h_m": 0.90,
        "a_v_m": 0.84,
        "length_m": 1.30,
        "width_m": 0.60,
        "bounds": (-1.5, -0.05, 1.0, 2.0),
        "start": (-1.1, 0.45, 0.0),
        "goal": (0.45, 1.75, 0.5 * math.pi),
        "plant_open_m": 0.01680342,
        "plant_closed_m": 0.01680755,
    },
)


def planted_wall_corner_obstacles(
    a_h: float = 0.90,
    a_v: float = 0.84,
    plant_m: float = 0.0,
) -> list[tuple[float, float, float, float]]:
    """Asymmetric 90-degree corridor with a compact planted plug protruding from the inner corner tip."""
    walls = [
        (-3.0, -1.0, a_v + 1.0, 0.0),   # bottom outer wall (y <= 0)
        (a_v, -1.0, a_v + 1.0, 3.0),    # right outer wall (x >= a_v)
        (-3.0, a_h, 0.0, 3.0),          # fixed inner corner (x <= 0, y >= a_h)
    ]
    if plant_m > 0.0:
        walls.append((-0.001, a_h - plant_m, plant_m, a_h + 0.001))
    return walls


def evaluate_planted_wall_single_cell(variant: str = "none") -> list[dict[str, Any]]:
    """Verify a single outer-complex gap cell flips connectivity at both registered resolutions."""
    rows: list[dict[str, Any]] = []
    for spec in PLANTED_WALL_SPECS:
        delta_m = float(spec["delta_m"])
        headings = int(spec["headings"])
        a_h = float(spec["a_h_m"])
        a_v = float(spec["a_v_m"])
        obs_open = planted_wall_corner_obstacles(a_h, a_v, float(spec["plant_open_m"]))
        obs_closed = planted_wall_corner_obstacles(a_h, a_v, float(spec["plant_closed_m"]))
        res_open = classify_fixture(
            bounds=spec["bounds"],
            delta_m=delta_m,
            headings=headings,
            length_m=float(spec["length_m"]),
            width_m=float(spec["width_m"]),
            obstacles=obs_open,
            start=spec["start"],
            goal=spec["goal"],
            variant=variant,
        )
        res_closed = classify_fixture(
            bounds=spec["bounds"],
            delta_m=delta_m,
            headings=headings,
            length_m=float(spec["length_m"]),
            width_m=float(spec["width_m"]),
            obstacles=obs_closed,
            start=spec["start"],
            goal=spec["goal"],
            variant=variant,
        )
        outer_open = res_open["outer"]
        outer_closed = res_closed["outer"]
        diff_mask = outer_open ^ outer_closed
        changed_coords = [[int(v) for v in row] for row in np.argwhere(diff_mask)]
        changed_se2 = len(changed_coords)
        all_closed_monotone = all(
            bool(outer_open[ix, iy, ik]) and not bool(outer_closed[ix, iy, ik])
            for ix, iy, ik in changed_coords
        )
        # Centered rectangles satisfy c(x, y, psi) == c(x, y, psi + pi), so closing one physical
        # pose removes its pi-symmetric twin at the exact same (ix, iy) spatial cell.
        unique_xy = {(ix, iy) for ix, iy, _ in changed_coords}
        is_single_pi_pair = (
            changed_se2 == 2
            and len(unique_xy) == 1
            and ((changed_coords[0][2] - changed_coords[1][2]) % headings == (headings // 2))
        )

        disconnecting: list[list[int]] = []
        non_disconnecting: list[list[int]] = []
        open_connected = periodic_6_connected_reachable(outer_open, res_open["starts"], res_open["goals"])
        if open_connected and changed_se2 <= 8:
            for ix, iy, ik in changed_coords:
                probe = outer_open.copy()
                probe[ix, iy, ik] = False
                still_conn = periodic_6_connected_reachable(probe, res_open["starts"], res_open["goals"])
                if not still_conn:
                    disconnecting.append([ix, iy, ik])
                else:
                    non_disconnecting.append([ix, iy, ik])

        single_cell_outer_flipped = (
            open_connected and is_single_pi_pair and len(disconnecting) == 1
        )
        unreachable_twin_stays_connected = (
            open_connected and is_single_pi_pair and len(non_disconnecting) == 1
        )
        flipped = (
            (res_open["verdict"] != "cut")
            and (res_closed["verdict"] == "cut")
            and all_closed_monotone
            and is_single_pi_pair
            and single_cell_outer_flipped
            and unreachable_twin_stays_connected
        )
        rows.append(
            {
                "lattice": spec["lattice"],
                "delta_m": delta_m,
                "headings": headings,
                "band_e_m": round(res_open["band_e_m"], 6),
                "plant_open_m": spec["plant_open_m"],
                "plant_closed_m": spec["plant_closed_m"],
                "open_verdict": res_open["verdict"],
                "closed_verdict": res_closed["verdict"],
                "open_outer_cells": res_open["outer_cells"],
                "closed_outer_cells": res_closed["outer_cells"],
                "changed_se2_cells": changed_se2,
                "changed_physical_poses": 1 if is_single_pi_pair else len(unique_xy),
                "bridge_cell": disconnecting[0] if len(disconnecting) == 1 else None,
                "unreachable_twin_cell": non_disconnecting[0] if len(non_disconnecting) == 1 else None,
                "single_cell_outer_flipped": single_cell_outer_flipped,
                "unreachable_twin_stays_connected": unreachable_twin_stays_connected,
                "flipped": flipped,
            }
        )
    return rows


def home_plan_fixtures() -> tuple[tuple[float, float, float, float], list[tuple[float, float, float, float]], list[dict[str, Any]]]:
    """Hand-authored apartment slice: hallway [0..3.0] x [0..0.95], Room A door 0.86 m, Room B door 0.72 m."""
    bounds = (-0.2, -1.2, 3.2, 2.2)
    # Hallway runs x in [0, 3.0], y in [0.0, 0.95] (0.95 m wide within 0.85..1.20 m)
    # Upper room (y in [1.05, 2.0]) accessed via Door A at x in [0.60, 1.46] (width 0.86 m)
    # Lower room (y in [-1.0, -0.10]) accessed via Door B at x in [1.70, 2.42] (width 0.72 m)
    obs = [
        (-0.2, -1.2, 0.0, 2.2),         # west boundary wall
        (3.0, -1.2, 3.2, 2.2),          # east boundary wall
        (-0.2, 2.0, 3.2, 2.2),          # north boundary wall
        (-0.2, -1.2, 3.2, -1.0),        # south boundary wall
        (0.0, 0.95, 0.60, 1.05),        # north hallway wall left of Door A
        (1.46, 0.95, 3.0, 1.05),        # north hallway wall right of Door A
        (0.0, -0.10, 1.70, 0.0),        # south hallway wall left of Door B
        (2.42, -0.10, 3.0, 0.0),        # south hallway wall right of Door B
    ]
    queries = [
        {
            "name": "home_doorA_wide_0.64x0.48",
            "length_m": 0.64,
            "width_m": 0.48,
            "start": (0.45, 0.48, 0.0),
            "goal": (1.03, 1.55, 0.5 * math.pi),
        },
        {
            "name": "home_doorB_nearfit_0.78x0.58",
            "length_m": 0.78,
            "width_m": 0.58,
            "start": (1.05, 0.48, 0.0),
            "goal": (2.06, -0.55, 1.5 * math.pi),
        },
        {
            "name": "home_doorB_toolarge_0.82x0.80",
            "length_m": 0.82,
            "width_m": 0.80,
            "start": (1.05, 0.48, 0.0),
            "goal": (2.06, -0.55, 1.5 * math.pi),
        },
    ]
    return bounds, obs, queries


def near_fit_exact_share(band_2e_m: float, door_range: tuple[float, float] = (0.70, 0.90), base_range: tuple[float, float] = (0.45, 0.70)) -> float:
    """Analytical area share inside [door_min..door_max] x [base_min..base_max] with 0 <= D - b < band_2e."""
    d0, d1 = door_range
    b0, b1 = base_range
    if not (math.isfinite(band_2e_m) and math.isfinite(d0) and math.isfinite(d1) and math.isfinite(b0) and math.isfinite(b1)):
        raise ValueError("near_fit_exact_share requires finite bounds and band")
    if d1 <= d0 or b1 <= b0:
        raise ValueError("near_fit_exact_share requires non-degenerate bounds")
    if band_2e_m <= 0.0:
        return 0.0
    total_area = (d1 - d0) * (b1 - b0)
    # Exact piecewise-linear integral of L(D) = max(0, min(b1, D) - max(b0, D - band_2e_m)) over [d0, d1].
    if d0 == b1 and band_2e_m <= min(d1 - d0, b1 - b0):
        return (0.5 * band_2e_m * band_2e_m) / total_area
    pts = sorted(
        {d0, d1}
        | {x for x in (b0, b1, b0 + band_2e_m, b1 + band_2e_m) if d0 < x < d1}
    )

    def slice_len(d: float) -> float:
        return max(0.0, min(b1, d) - max(b0, d - band_2e_m))

    area = 0.0
    for left, right in zip(pts, pts[1:]):
        area += 0.5 * (slice_len(left) + slice_len(right)) * (right - left)
    return area / total_area


def near_fit_monte_carlo(band_2e_m: float, samples: int = 200_000, seed: int = 1925) -> float:
    rng = random.Random(seed)
    hits = 0
    for _ in range(samples):
        d = rng.uniform(0.70, 0.90)
        b = rng.uniform(0.45, 0.70)
        if 0.0 <= (d - b) < band_2e_m:
            hits += 1
    return hits / float(samples)


def disc_screens_for_corner(length_m: float, width_m: float, corridor_a_m: float = 0.90) -> dict[str, Any]:
    inscribed_diam = width_m
    circum_diam = math.hypot(length_m, width_m)
    return {
        "inscribed_diam_m": inscribed_diam,
        "inscribed_accepts": inscribed_diam <= corridor_a_m,
        "circumscribed_diam_m": circum_diam,
        "circumscribed_accepts": circum_diam <= corridor_a_m,
    }


def evaluate_case(
    *,
    name: str,
    fixture: str,
    bounds: tuple[float, float, float, float],
    obstacles: list[tuple[float, float, float, float]],
    length_m: float,
    width_m: float,
    start: tuple[float, float, float | None],
    goal: tuple[float, float, float | None],
    resolutions: tuple[dict[str, Any], ...] = DEFAULT_RESOLUTIONS,
    variant: str = "none",
    bf_oracle: dict[str, Any] | None = None,
) -> dict[str, Any]:
    if bf_oracle is None:
        finest = resolutions[-1]
        bf_oracle = lazy_brute_force_4x(
            bounds=bounds,
            delta_m=finest["delta_m"],
            headings=finest["headings"],
            length_m=length_m,
            width_m=width_m,
            obstacles=obstacles,
            start=start,
            goal=goal,
            factor=4,
        )

    bf_budget_exhausted = bool(bf_oracle.get("budget_exhausted", False))
    raw_passable = bf_oracle.get("passable")
    if bf_budget_exhausted or raw_passable is None or bf_oracle.get("status") == "unknown":
        bf_passable: bool | None = None
        oracle_status = "unknown"
    else:
        bf_passable = bool(raw_passable)
        oracle_status = "passable" if bf_passable else "impassable"
    oracle_method = str(bf_oracle.get("method", "budget_exhausted" if oracle_status == "unknown" else "external"))
    oracle_exclusion_verified = bool(bf_oracle.get("exclusion_verified", False)) if bf_passable is False else False
    oracle_certificate = bf_oracle.get("exclusion_certificate") if bf_passable is False else None

    per_res = []
    false_witnesses_total = 0
    false_cuts_total = 0
    unverified_cuts_total = 0
    first_offense = None
    for lat in resolutions:
        res = classify_fixture(
            bounds=bounds,
            delta_m=lat["delta_m"],
            headings=lat["headings"],
            length_m=length_m,
            width_m=width_m,
            obstacles=obstacles,
            start=start,
            goal=goal,
            variant=variant,
        )
        fw, bad_cfg = verify_witness_exact_collision_free(res, length_m, width_m, obstacles)
        if res["verdict"] == "witness" and bf_passable is False and fw == 0:
            fw = 1
        fc = 1 if (res["verdict"] == "cut" and bf_passable is True) else 0
        uc = 1 if (res["verdict"] == "cut" and bf_passable is None) else 0
        false_witnesses_total += fw
        false_cuts_total += fc
        unverified_cuts_total += uc
        if first_offense is None and (fw > 0 or fc > 0):
            first_offense = {"fixture": name, "cfg": bad_cfg or list(start)}
        per_res.append(
            {
                "lattice": lat["name"],
                "delta_m": lat["delta_m"],
                "headings": lat["headings"],
                "band_e_m": round(res["band_e_m"], 6),
                "verdict": res["verdict"],
                "false_witnesses": fw,
                "false_cuts": fc,
                "unverified_cuts": uc,
                "oracle_status": oracle_status,
                "inner_cells": res["inner_cells"],
                "outer_cells": res["outer_cells"],
                "total_cells": res["total_cells"],
            }
        )
    return {
        "name": name,
        "fixture": fixture,
        "length_m": length_m,
        "width_m": width_m,
        "brute_force_passable": bf_passable,
        "oracle_status": oracle_status,
        "oracle_budget_exhausted": bf_budget_exhausted,
        "oracle_method": oracle_method,
        "oracle_exclusion_verified": oracle_exclusion_verified,
        "oracle_certificate": oracle_certificate,
        "false_witnesses": false_witnesses_total,
        "false_cuts": false_cuts_total,
        "unverified_cuts": unverified_cuts_total,
        "first_offense": first_offense,
        "per_resolution": per_res,
    }


def run_pilot(variant: str = "none") -> dict[str, Any]:
    repo_root = Path(__file__).resolve().parents[3]
    proto_path = repo_root / PROTOCOL_REL
    proto_blake3 = f"blake3:{compute_blake3_hex(proto_path)}"

    c_bounds = (-1.8, -0.1, 1.0, 2.3)
    c_obs = corner_obstacles(0.90)
    corner_start = (-1.1, 0.45, 0.0)
    corner_goal = (0.45, 1.75, 0.5 * math.pi)

    cases = []
    # 1. Ladder (thin rod around a=0.90 m corner: closed form 2*sqrt(2)*0.90 = 2.5456 m)
    # Note: width=0.0 thin rod. Use L=1.70 m (pass) vs L=2.65 m (jam).
    cases.append(
        evaluate_case(
            name="ladder_pass_1.70m",
            fixture="ladder",
            bounds=c_bounds,
            obstacles=c_obs,
            length_m=1.70,
            width_m=0.0,
            start=corner_start,
            goal=corner_goal,
            variant=variant,
        )
    )
    cases.append(
        evaluate_case(
            name="ladder_jam_2.65m",
            fixture="ladder",
            bounds=c_bounds,
            obstacles=c_obs,
            length_m=2.65,
            width_m=0.0,
            start=corner_start,
            goal=corner_goal,
            variant=variant,
        )
    )

    # 2. Rectangle round corner (KA-448: a=0.90, b=0.60 -> limit 1.3456 m)
    # Near-limit cases catch omit_heading_term mutant cleanly while keeping runtime crisp!
    cases.append(
        evaluate_case(
            name="rect_pass_1.30m",
            fixture="rectangle",
            bounds=c_bounds,
            obstacles=c_obs,
            length_m=1.30,
            width_m=0.60,
            start=corner_start,
            goal=corner_goal,
            variant=variant,
        )
    )
    cases.append(
        evaluate_case(
            name="rect_jam_1.36m",
            fixture="rectangle",
            bounds=c_bounds,
            obstacles=c_obs,
            length_m=1.36,
            width_m=0.60,
            start=corner_start,
            goal=corner_goal,
            variant=variant,
        )
    )
    cases.append(
        evaluate_case(
            name="rect_jam_1.40m",
            fixture="rectangle",
            bounds=c_bounds,
            obstacles=c_obs,
            length_m=1.40,
            width_m=0.60,
            start=corner_start,
            goal=corner_goal,
            variant=variant,
        )
    )

    # 3. Doorway sandwich (w=0.48 m, rho=0.40 m): passable D=0.66 m, near-fit D=0.52 m, impassable D=0.44 m
    d_bounds = (-0.75, -0.55, 0.75, 0.55)
    for d_name, d_val in (("door_pass_0.66m", 0.66), ("door_near_0.52m", 0.52), ("door_cut_0.44m", 0.44)):
        cases.append(
            evaluate_case(
                name=d_name,
                fixture="doorway",
                bounds=d_bounds,
                obstacles=doorway_obstacles(d_val),
                length_m=0.64,
                width_m=0.48,
                start=(-0.45, 0.0, 0.0),
                goal=(0.45, 0.0, 0.0),
                variant=variant,
            )
        )

    # 4. Planted wall closing a single outer-complex gap cell at both registered resolutions (50 mm and 12.5 mm)
    planted_wall_rows = evaluate_planted_wall_single_cell(variant=variant)
    planted_wall_flipped = bool(planted_wall_rows) and all(row["flipped"] for row in planted_wall_rows)

    # 5. Home plan (2 resolutions vs 4x-finer brute force)
    h_bounds, h_obs, h_queries = home_plan_fixtures()
    home_results = []
    for hq in h_queries:
        res_h = evaluate_case(
            name=hq["name"],
            fixture="home_plan",
            bounds=h_bounds,
            obstacles=h_obs,
            length_m=hq["length_m"],
            width_m=hq["width_m"],
            start=hq["start"],
            goal=hq["goal"],
            variant=variant,
        )
        cases.append(res_h)
        home_results.append(res_h)

    unresolved_by_res: dict[str, float] = {}
    for lat in DEFAULT_RESOLUTIONS:
        lname = lat["name"]
        rows = [
            pr
            for hr in home_results
            for pr in hr["per_resolution"]
            if pr["lattice"] == lname
        ]
        unresolved_count = sum(1 for pr in rows if pr["verdict"] == "unresolved")
        unresolved_by_res[lname] = unresolved_count / float(max(1, len(rows)))

    # 6. Near-fit arithmetic (KA-449)
    _, _, e_50 = cell_error_terms_m(0.050, 32, 0.40)
    _, _, e_12 = cell_error_terms_m(0.0125, 128, 0.40)
    _, _, e_05 = cell_error_terms_m(0.005, 512, 0.40)

    total_fw = sum(c["false_witnesses"] for c in cases)
    total_fc = sum(c["false_cuts"] for c in cases)
    total_unknown_oracles = sum(
        1 for c in cases if c["oracle_status"] == "unknown" or c["oracle_budget_exhausted"]
    )
    total_unverified_cuts = sum(c["unverified_cuts"] for c in cases)
    falsifier_tripped = (total_fw > 0) or (total_fc > 0) or (not planted_wall_flipped)
    if falsifier_tripped:
        verdict = "falsifier-holds"
    elif total_unknown_oracles > 0 or total_unverified_cuts > 0:
        verdict = "inconclusive"
    else:
        verdict = "falsifier-rejected"

    return {
        "schema": "frob.pilot.clearance/1",
        "pilot_id": PILOT_ID,
        "bead": BEAD_ID,
        "variant": variant,
        "protocol_path": PROTOCOL_REL,
        "protocol_blake3": proto_blake3,
        "environment": f"{platform.system()}-{platform.machine()}; Python {platform.python_version()}",
        "verdict": verdict,
        "total_false_witnesses": total_fw,
        "total_false_cuts": total_fc,
        "total_unknown_oracles": total_unknown_oracles,
        "total_unverified_cuts": total_unverified_cuts,
        "planted_wall_open_verdict": planted_wall_rows[0]["open_verdict"],
        "planted_wall_closed_verdict": planted_wall_rows[0]["closed_verdict"],
        "planted_wall_per_resolution": planted_wall_rows,
        "planted_wall_flipped": planted_wall_flipped,
        "home_unresolved_share": unresolved_by_res,
        "ka": {
            "ka448_corner_limit_m": 2.0 * math.sqrt(2.0) * 0.90 - 2.0 * 0.60,
            "ka449_e_50mm_32_mm": round(e_50 * 1000.0, 3),
            "ka449_e_12p5mm_128_mm": round(e_12 * 1000.0, 3),
            "ka449_e_5mm_512_mm": round(e_05 * 1000.0, 3),
            "ka451_band_2e_mm": round(2.0 * e_50 * 1000.0, 3),
            "near_fit_share_50mm": round(near_fit_exact_share(2.0 * e_50), 4),
            "near_fit_share_12p5mm": round(near_fit_exact_share(2.0 * e_12), 4),
            "near_fit_share_5mm": round(near_fit_exact_share(2.0 * e_05), 4),
            "disc_1_30m": disc_screens_for_corner(1.30, 0.60, 0.90),
            "disc_1_40m": disc_screens_for_corner(1.40, 0.60, 0.90),
        },
        "cases": cases,
    }


def main() -> int:
    ap = argparse.ArgumentParser(description="PILOT-C-33 clearance complexes runner")
    ap.add_argument("--variant", default="none", choices=("none", "omit_heading_term", "omit_cell_error_e"))
    ap.add_argument("--out-json", default="")
    args = ap.parse_args()

    report = run_pilot(variant=args.variant)
    text = json.dumps(report, indent=2, sort_keys=True) + "\n"
    if args.out_json:
        Path(args.out_json).parent.mkdir(parents=True, exist_ok=True)
        Path(args.out_json).write_text(text, encoding="utf-8")
    sys.stdout.write(text)
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
