#!/usr/bin/env python3
"""PILOT-FREEPERIOD-01 (N22c-35): Autonomous periodic orbits by section form and bordered form.

Standalone prototype outside the Cargo workspace comparing the Poincaré section form and the
phase-conditioned bordered form across three autonomous benchmark systems:
  1. Planar loop (smooth limit cycle: r' = r*(mu - r), phi' = 1 in Cartesian coords;
     mu in {0.1, 0.5, 1.0, 2.0}; exact multipliers 1 and exp(-2*pi*mu); dr*/dmu = 1, dT*/dmu = 0).
  2. Rimless wheel (1-DOF hybrid passive walker, KA-560; 8 spokes alpha = pi/8, l = 1 m,
     gamma = 0.08 rad, g = 9.81 m/s^2; exact omega*^2 = 1.2000, multipliers 1 and cos^2(2*alpha) = 0.5).
  3. Compass gait (2-DOF hybrid passive dynamic walker, Goswami-Thuilot-Espiau benchmark;
     m_H = 10 kg, m = 5 kg at mid-leg a = b = 0.5 m, l = 1 m, slope gamma = 3 deg, g = 9.81 m/s^2),
     cross-checked against an independent 48-digit (>= 45 required) extended-precision (decimal.Decimal)
     Gragg-Bulirsch-Stoer integration with heel-strike event bisection to <= 1e-26 s (<= 1e-25 s required)
     and central-difference Jacobian.

Also exercises both mandatory negative controls:
  - Clock-forced stroboscopic map at fixed T = 2*pi on the planar loop (singular I - M).
  - Omitting the saltation term (using bare reset Jacobian DR instead of Xi) on the hybrid systems.
"""

from __future__ import annotations

import argparse
from decimal import Decimal, localcontext
import json
import math
import platform
import subprocess
import sys
from pathlib import Path
from typing import Any, Callable

import numpy as np
try:
    from scipy.integrate import solve_ivp as _scipy_solve_ivp
except ImportError:
    _scipy_solve_ivp = None

PILOT_ID = "PILOT-FREEPERIOD-01"
BEAD_ID = "N22c-35"
PROTOCOL_REL = "docs/pilots/free-period-orbits.md"

GRAVITY = 9.81
FORM_DISAGREEMENT_MAX = 1e-6
CLOSED_FORM_ERROR_MAX = 1e-9
SINGULAR_DET_MAX = 1e-12

PLANAR_MUS: tuple[float, ...] = (0.1, 0.5, 1.0, 2.0)

# Rimless wheel benchmark (KA-560)
RIMLESS_SPOKES = 8
RIMLESS_ALPHA = math.pi / float(RIMLESS_SPOKES)
RIMLESS_L = 1.0
RIMLESS_GAMMA = 0.08

# Compass gait benchmark (Goswami, Thuilot & Espiau 1998)
CG_MH = 10.0
CG_M = 5.0
CG_A = 0.5
CG_B = 0.5
CG_L = CG_A + CG_B
CG_GAMMA_DEG = 3.0
CG_GAMMA = math.radians(CG_GAMMA_DEG)

# Extended-precision compass-gait settings (>= 30 significant digits, event bisection <= 1e-25 s)
CG_EXT_DIGITS = 48
CG_EXT_BISECT_TOL = Decimal("1e-26")
CG_EXT_FD_STEP = Decimal("1e-12")


def compute_blake3_hex(path: Path) -> str:
    out = subprocess.check_output(["b3sum", "--no-names", str(path)], text=True, timeout=30).strip()
    if len(out) != 64:
        raise RuntimeError(f"unexpected b3sum digest for {path}: {out!r}")
    return out


class _IvpResult:
    """Minimal scipy.integrate.OdeResult-compatible return container for pure-NumPy fallback."""

    def __init__(
        self,
        *,
        success: bool,
        message: str,
        t: np.ndarray,
        y: np.ndarray,
        t_events: list[np.ndarray],
    ) -> None:
        self.success = success
        self.message = message
        self.t = t
        self.y = y
        self.t_events = t_events


def _dopri5_step(
    fun: Callable[[float, np.ndarray], np.ndarray],
    t: float,
    y: np.ndarray,
    h: float,
    k1: np.ndarray,
) -> tuple[np.ndarray, np.ndarray, np.ndarray]:
    """Single Hairer-Norsett-Wanner Dormand-Prince RK5(4) step with FSAL stage k7 and error vector."""
    k2 = fun(t + h * (1.0 / 5.0), y + h * ((1.0 / 5.0) * k1))
    k3 = fun(t + h * (3.0 / 10.0), y + h * ((3.0 / 40.0) * k1 + (9.0 / 40.0) * k2))
    k4 = fun(
        t + h * (4.0 / 5.0),
        y + h * ((44.0 / 45.0) * k1 - (56.0 / 15.0) * k2 + (32.0 / 9.0) * k3),
    )
    k5 = fun(
        t + h * (8.0 / 9.0),
        y
        + h
        * (
            (19372.0 / 6561.0) * k1
            - (25360.0 / 2187.0) * k2
            + (64448.0 / 6561.0) * k3
            - (212.0 / 729.0) * k4
        ),
    )
    k6 = fun(
        t + h,
        y
        + h
        * (
            (9017.0 / 3168.0) * k1
            - (355.0 / 33.0) * k2
            + (46732.0 / 5247.0) * k3
            + (49.0 / 176.0) * k4
            - (5103.0 / 18656.0) * k5
        ),
    )
    y_new = y + h * (
        (35.0 / 384.0) * k1
        + (500.0 / 1113.0) * k3
        + (125.0 / 192.0) * k4
        - (2187.0 / 6784.0) * k5
        + (11.0 / 84.0) * k6
    )
    k7 = fun(t + h, y_new)
    err = h * (
        (71.0 / 57600.0) * k1
        - (71.0 / 16695.0) * k3
        + (71.0 / 1920.0) * k4
        - (17253.0 / 339200.0) * k5
        + (22.0 / 525.0) * k6
        - (1.0 / 40.0) * k7
    )
    return y_new, k7, err


def _dopri5_solve_ivp(
    fun: Callable[[float, np.ndarray], np.ndarray],
    t_span: tuple[float, float],
    y0: np.ndarray,
    *,
    events: Any = None,
    rtol: float = 1e-13,
    atol: float = 1e-15,
    max_steps: int = 200_000,
) -> _IvpResult:
    """Pure-NumPy adaptive DOPRI5 fallback used only when scipy.integrate is unavailable."""
    if rtol <= 0.0 or atol < 0.0:
        raise ValueError(f"invalid tolerances rtol={rtol}, atol={atol}")
    t0 = float(t_span[0])
    t_end = float(t_span[1])
    y = np.asarray(y0, dtype=np.float64).copy()

    if events is None:
        event_list: list[Any] = []
    elif callable(events):
        event_list = [events]
    else:
        event_list = list(events)
    t_events_lists: list[list[float]] = [[] for _ in event_list]

    span = t_end - t0
    if span == 0.0:
        return _IvpResult(
            success=True,
            message="Zero-length integration span.",
            t=np.array([t0], dtype=np.float64),
            y=y[:, None],
            t_events=[np.array([], dtype=np.float64) for _ in event_list],
        )

    direction = 1.0 if span > 0.0 else -1.0
    h_max = min(0.05, abs(span)) if event_list else abs(span)
    h = direction * min(h_max, 0.01, abs(span) * 0.1)

    t = t0
    k1 = np.asarray(fun(t, y), dtype=np.float64)
    if not (np.all(np.isfinite(y)) and np.all(np.isfinite(k1))):
        return _IvpResult(
            success=False,
            message="Non-finite initial state or derivative in pure-NumPy DOPRI5 fallback.",
            t=np.array([t0], dtype=np.float64),
            y=y[:, None],
            t_events=[np.array([], dtype=np.float64) for _ in event_list],
        )
    g_prev = [float(ev(t, y)) for ev in event_list]
    t_hist = [t]
    y_hist = [y.copy()]

    for _ in range(max_steps):
        if direction * (t_end - t) <= 0.0:
            break
        if direction * (t + h - t_end) > 0.0:
            h = t_end - t
        if abs(h) == 0.0 or t + h == t:
            if abs(t_end - t) <= 1e-15 * max(1.0, abs(t), abs(t_end)):
                break
            return _IvpResult(
                success=False,
                message="Required step size is less than spacing between numbers.",
                t=np.array(t_hist, dtype=np.float64),
                y=np.column_stack(y_hist),
                t_events=[np.array(ev_ts, dtype=np.float64) for ev_ts in t_events_lists],
            )

        y_new, k7, err = _dopri5_step(fun, t, y, h, k1)
        if not (np.all(np.isfinite(y_new)) and np.all(np.isfinite(k7)) and np.all(np.isfinite(err))):
            h *= 0.2
            if abs(h) < 1e-15 * max(1.0, abs(t)) or t + h == t:
                return _IvpResult(
                    success=False,
                    message="Non-finite state encountered in pure-NumPy DOPRI5 fallback.",
                    t=np.array(t_hist, dtype=np.float64),
                    y=np.column_stack(y_hist),
                    t_events=[np.array(ev_ts, dtype=np.float64) for ev_ts in t_events_lists],
                )
            continue
        scale = np.maximum(atol + rtol * np.maximum(np.abs(y), np.abs(y_new)), 1e-300)
        err_norm = float(np.sqrt(np.mean((err / scale) ** 2)))
        if not math.isfinite(err_norm):
            h *= 0.2
            if abs(h) < 1e-15 * max(1.0, abs(t)) or t + h == t:
                return _IvpResult(
                    success=False,
                    message="Non-finite error norm in pure-NumPy DOPRI5 fallback.",
                    t=np.array(t_hist, dtype=np.float64),
                    y=np.column_stack(y_hist),
                    t_events=[np.array(ev_ts, dtype=np.float64) for ev_ts in t_events_lists],
                )
            continue

        if err_norm <= 1.0:
            t_next = t + h
            if event_list:
                g_next = [float(ev(t_next, y_new)) for ev in event_list]
                hits: list[tuple[float, int, bool, np.ndarray]] = []
                for idx, ev in enumerate(event_list):
                    ev_dir = float(getattr(ev, "direction", 0.0))
                    gp = g_prev[idx]
                    gn = g_next[idx]
                    if ev_dir > 0.0:
                        crossed = gp < 0.0 and gn >= 0.0
                    elif ev_dir < 0.0:
                        crossed = gp > 0.0 and gn <= 0.0
                    else:
                        crossed = (gp < 0.0 <= gn) or (gp > 0.0 >= gn)
                    if crossed:
                        if gn == 0.0:
                            t_hit = t_next
                            y_hit = y_new.copy()
                        else:
                            t_lo, t_hi = t, t_next
                            tol_t = 1e-15 * max(1.0, abs(t), abs(t_next))
                            for _ in range(60):
                                if abs(t_hi - t_lo) <= tol_t:
                                    break
                                t_mid = 0.5 * (t_lo + t_hi)
                                y_mid, _, _ = _dopri5_step(fun, t, y, t_mid - t, k1)
                                g_mid = float(ev(t_mid, y_mid))
                                if (gp < 0.0 and g_mid < 0.0) or (gp > 0.0 and g_mid > 0.0):
                                    t_lo = t_mid
                                else:
                                    t_hi = t_mid
                            t_hit = 0.5 * (t_lo + t_hi)
                            y_hit, _, _ = _dopri5_step(fun, t, y, t_hit - t, k1)
                        hits.append((t_hit, idx, bool(getattr(ev, "terminal", False)), y_hit))

                if hits:
                    hits.sort(key=lambda item: direction * item[0])
                    for t_hit, idx, is_term, y_hit in hits:
                        t_events_lists[idx].append(t_hit)
                        if is_term:
                            t_hist.append(t_hit)
                            y_hist.append(y_hit)
                            return _IvpResult(
                                success=True,
                                message="A termination event occurred.",
                                t=np.array(t_hist, dtype=np.float64),
                                y=np.column_stack(y_hist),
                                t_events=[np.array(ev_ts, dtype=np.float64) for ev_ts in t_events_lists],
                            )
                g_prev = g_next

            t = t_next
            y = y_new
            k1 = k7
            t_hist.append(t)
            y_hist.append(y.copy())
            factor = 10.0 if err_norm == 0.0 else min(10.0, max(0.2, 0.9 * (err_norm**-0.2)))
            h = direction * min(h_max, abs(h) * factor)
        else:
            factor = max(0.2, min(0.9, 0.9 * (err_norm**-0.2)))
            h *= factor
            if abs(h) < 1e-15 * max(1.0, abs(t)):
                return _IvpResult(
                    success=False,
                    message="Required step size is less than spacing between numbers.",
                    t=np.array(t_hist, dtype=np.float64),
                    y=np.column_stack(y_hist),
                    t_events=[np.array(ev_ts, dtype=np.float64) for ev_ts in t_events_lists],
                )
    else:
        return _IvpResult(
            success=False,
            message=f"Pure-NumPy DOPRI5 exceeded max_steps={max_steps}.",
            t=np.array(t_hist, dtype=np.float64),
            y=np.column_stack(y_hist),
            t_events=[np.array(ev_ts, dtype=np.float64) for ev_ts in t_events_lists],
        )

    return _IvpResult(
        success=True,
        message="The solver successfully reached the end of the integration interval.",
        t=np.array(t_hist, dtype=np.float64),
        y=np.column_stack(y_hist),
        t_events=[np.array(ev_ts, dtype=np.float64) for ev_ts in t_events_lists],
    )


def solve_ivp(
    fun: Callable[[float, np.ndarray], np.ndarray],
    t_span: tuple[float, float],
    y0: np.ndarray,
    *,
    method: str = "DOP853",
    events: Any = None,
    rtol: float = 1e-13,
    atol: float = 1e-15,
) -> Any:
    """Use scipy.integrate.solve_ivp when available; fall back to pure-NumPy DOPRI5 otherwise."""
    if _scipy_solve_ivp is not None:
        return _scipy_solve_ivp(fun, t_span, y0, method=method, events=events, rtol=rtol, atol=atol)
    return _dopri5_solve_ivp(fun, t_span, y0, events=events, rtol=rtol, atol=atol)


# ============================================================================
# Shared hybrid orbit linear algebra: saltation, projection, multiplier match
# ============================================================================


def saltation_matrix(
    dr: np.ndarray,
    f_minus: np.ndarray,
    f_plus: np.ndarray,
    dg: np.ndarray,
) -> np.ndarray:
    """Exact saltation matrix Xi = DR + (f^+ - DR f^-) Dg / (Dg f^-)."""
    denom = float(np.dot(dg, f_minus))
    if abs(denom) < 1e-14:
        raise ValueError(f"non-transverse guard crossing: Dg . f^- = {denom}")
    jump = f_plus - dr @ f_minus
    return dr + np.outer(jump, dg) / denom


def section_projection(f_plus: np.ndarray, dg: np.ndarray) -> np.ndarray:
    """Oblique projection P = I - f^+ dg^T / (dg^T f^+) removing the flow direction."""
    denom = float(np.dot(dg, f_plus))
    if abs(denom) < 1e-14:
        raise ValueError(f"non-transverse section: dg . f^+ = {denom}")
    n = f_plus.shape[0]
    return np.eye(n, dtype=np.float64) - np.outer(f_plus, dg) / denom


def restrict_to_section(
    monodromy: np.ndarray,
    f_plus: np.ndarray,
    dg: np.ndarray,
    tangent_basis: np.ndarray,
) -> np.ndarray:
    """Restrict projected Jacobian P * M onto an orthonormal basis of T_x Sigma (n x (n-1))."""
    proj = section_projection(f_plus, dg)
    return tangent_basis.T @ (proj @ monodromy) @ tangent_basis


def orthonormal_tangent_basis(normal: np.ndarray) -> np.ndarray:
    """Deterministic orthonormal basis spanning {v : normal . v = 0} (shape n x (n-1))."""
    n = normal.shape[0]
    norm = float(np.linalg.norm(normal))
    if norm == 0.0:
        raise ValueError("tangent basis normal vector must be non-zero")
    u = normal / norm
    _, _, vt = np.linalg.svd(u.reshape(1, n), full_matrices=True)
    return vt[1:, :].T


def split_trivial_multiplier(
    monodromy: np.ndarray,
    flow_vec: np.ndarray,
) -> tuple[complex, list[complex], float]:
    """Identify the trivial Floquet multiplier at +1 via alignment with flow eigenvector f(x*)."""
    eigvals, eigvecs = np.linalg.eig(monodromy)
    f_unit = flow_vec / np.linalg.norm(flow_vec)
    scores = []
    for i in range(len(eigvals)):
        v = eigvecs[:, i]
        v_norm = float(np.linalg.norm(v))
        align = float(abs(np.vdot(f_unit, v / v_norm))) if v_norm > 0.0 else 0.0
        # Prefer high alignment with flow vector and closeness to +1.
        scores.append((align - 0.5 * abs(eigvals[i] - 1.0), align, i))
    scores.sort(reverse=True)
    _, best_align, triv_idx = scores[0]
    trivial = complex(eigvals[triv_idx])
    nontrivial = [complex(eigvals[i]) for i in range(len(eigvals)) if i != triv_idx]
    return trivial, sort_complex_multipliers(nontrivial), best_align


def sort_complex_multipliers(vals: list[complex]) -> list[complex]:
    """Canonical ordering by descending |lambda|, then descending Re, then descending Im."""
    return sorted(vals, key=lambda z: (-abs(z), -z.real, -z.imag))


def max_multiplier_disagreement(a: list[complex], b: list[complex]) -> float:
    """Minimum-weight matching max |a_i - b_{perm(i)}| across two equal-length multiplier lists."""
    if len(a) != len(b):
        raise ValueError(f"multiplier count mismatch: {len(a)} vs {len(b)}")
    n = len(a)
    if n == 0:
        return 0.0
    if n == 1:
        return float(abs(a[0] - b[0]))
    from itertools import permutations

    best = math.inf
    for perm in permutations(range(n)):
        d = max(abs(a[i] - b[perm[i]]) for i in range(n))
        if d < best:
            best = d
    return float(best)


def format_multipliers(vals: list[complex]) -> list[dict[str, float]]:
    out = []
    for z in sort_complex_multipliers(vals):
        im = 0.0 if abs(z.imag) < 1e-13 else float(z.imag)
        out.append({"re": float(z.real), "im": im, "abs": float(abs(z))})
    return out


def bordered_cond(b_mat: np.ndarray) -> float:
    sv = np.linalg.svd(b_mat, compute_uv=False)
    if sv[-1] == 0.0:
        return math.inf
    return float(sv[0] / sv[-1])


# ============================================================================
# System 1: Planar loop  r' = r*(mu - r), phi' = 1  (integrated in Cartesian)
# ============================================================================


def planar_exact_radius(r0: float, mu: float, t: float) -> float:
    """Closed-form solution r(t) = mu*r0*exp(mu*t) / (mu + r0*(exp(mu*t) - 1))."""
    emt = math.exp(mu * t)
    return (mu * r0 * emt) / (mu + r0 * (emt - 1.0))


def planar_rhs(x: np.ndarray, mu: float) -> np.ndarray:
    px, py = float(x[0]), float(x[1])
    r = math.hypot(px, py)
    s = mu - r
    return np.array([px * s - py, py * s + px], dtype=np.float64)


def planar_jac_x(x: np.ndarray, mu: float) -> np.ndarray:
    px, py = float(x[0]), float(x[1])
    r = math.hypot(px, py)
    s = mu - r
    inv_r = 1.0 / r
    return np.array(
        [
            [s - px * px * inv_r, -px * py * inv_r - 1.0],
            [-px * py * inv_r + 1.0, s - py * py * inv_r],
        ],
        dtype=np.float64,
    )


def planar_jac_mu(x: np.ndarray) -> np.ndarray:
    return np.array([float(x[0]), float(x[1])], dtype=np.float64)


def planar_integrate_variational(
    x0: np.ndarray,
    t_end: float,
    mu: float,
    *,
    with_param_sens: bool = False,
) -> tuple[np.ndarray, np.ndarray, np.ndarray | None]:
    """Integrate planar loop + tangent map Phi (and optionally dx/dmu) via DOP853."""
    if with_param_sens:
        y0 = np.concatenate([x0, np.eye(2).ravel(), np.zeros(2)])

        def ode(_t: float, y: np.ndarray) -> np.ndarray:
            pos = y[:2]
            phi = y[2:6].reshape(2, 2)
            sens = y[6:8]
            jx = planar_jac_x(pos, mu)
            return np.concatenate([planar_rhs(pos, mu), (jx @ phi).ravel(), jx @ sens + planar_jac_mu(pos)])
    else:
        y0 = np.concatenate([x0, np.eye(2).ravel()])

        def ode(_t: float, y: np.ndarray) -> np.ndarray:
            pos = y[:2]
            phi = y[2:6].reshape(2, 2)
            jx = planar_jac_x(pos, mu)
            return np.concatenate([planar_rhs(pos, mu), (jx @ phi).ravel()])

    sol = solve_ivp(ode, (0.0, t_end), y0, method="DOP853", rtol=1e-13, atol=1e-15)
    if not sol.success:
        raise RuntimeError(f"planar DOP853 failed: {sol.message}")
    yf = sol.y[:, -1]
    return yf[:2], yf[2:6].reshape(2, 2), (yf[6:8] if with_param_sens else None)


def planar_return_map(r_val: float, mu: float) -> tuple[float, float, np.ndarray]:
    """Poincaré return map on Sigma = {y = 0, x > 0} (crossings with y' > 0)."""
    y0 = np.array([r_val, 0.0, 1.0, 0.0, 0.0, 1.0], dtype=np.float64)

    def ode(_t: float, y: np.ndarray) -> np.ndarray:
        pos = y[:2]
        phi = y[2:6].reshape(2, 2)
        return np.concatenate([planar_rhs(pos, mu), (planar_jac_x(pos, mu) @ phi).ravel()])

    def guard(t: float, y: np.ndarray) -> float:
        return 1.0 if t < 1.0 else float(y[1])

    guard.terminal = True  # type: ignore[attr-defined]
    guard.direction = 1.0  # type: ignore[attr-defined]

    sol = solve_ivp(ode, (0.0, 8.0), y0, method="DOP853", events=guard, rtol=1e-13, atol=1e-15)
    if not sol.success or len(sol.t_events[0]) == 0:
        raise RuntimeError(f"planar guard missed for mu={mu}, r={r_val}")
    t_hit = float(sol.t_events[0][0])
    # Refine event time by 2 scalar Newton steps using exact ODE evaluation for machine precision.
    xf, phi, _ = planar_integrate_variational(np.array([r_val, 0.0]), t_hit, mu)
    for _ in range(3):
        f_end = planar_rhs(xf, mu)
        dt = -xf[1] / f_end[1]
        t_hit += dt
        xf, phi, _ = planar_integrate_variational(np.array([r_val, 0.0]), t_hit, mu)
        if abs(dt) < 1e-15:
            break
    return float(xf[0]), t_hit, phi


def run_planar_case(mu: float) -> dict[str, Any]:
    exact_mult = math.exp(-2.0 * math.pi * mu)
    exact_period = 2.0 * math.pi
    dg = np.array([0.0, 1.0], dtype=np.float64)
    basis = np.array([[1.0], [0.0]], dtype=np.float64)

    # 1. Section form: Newton on r in Sigma = {y = 0, x > 0}
    r_cur = mu * 1.15 + 0.05
    sec_iters = 0
    for it in range(1, 30):
        r_next, t_sec, m_sec = planar_return_map(r_cur, mu)
        f_plus = planar_rhs(np.array([r_next, 0.0]), mu)
        dp = restrict_to_section(m_sec, f_plus, dg, basis)
        res = r_next - r_cur
        sec_iters = it
        if abs(res) < 1e-13:
            break
        r_cur -= res / (float(dp[0, 0]) - 1.0)
    else:
        raise RuntimeError(f"planar section Newton did not converge for mu={mu}: res={res}")
    r_next, t_sec, m_sec = planar_return_map(r_cur, mu)
    f_sec = planar_rhs(np.array([r_cur, 0.0]), mu)
    dp_sec = restrict_to_section(m_sec, f_sec, dg, basis)
    mult_sec = [complex(float(dp_sec[0, 0]))]

    # 2. Bordered form: unknowns (x, y, T) with phase condition <x - x_ref, f(x_ref)> = 0
    x_ref = np.array([mu * 1.10, 0.0], dtype=np.float64)
    f_ref = planar_rhs(x_ref, mu)
    x_cur = x_ref.copy()
    t_cur = exact_period * 0.97
    brd_iters = 0
    b_mat = np.zeros((3, 3), dtype=np.float64)
    for it in range(1, 30):
        xf, m_brd, _ = planar_integrate_variational(x_cur, t_cur, mu)
        f_end = planar_rhs(xf, mu)
        residual = np.array([xf[0] - x_cur[0], xf[1] - x_cur[1], float(np.dot(x_cur - x_ref, f_ref))])
        b_mat = np.zeros((3, 3), dtype=np.float64)
        b_mat[:2, :2] = m_brd - np.eye(2)
        b_mat[:2, 2] = f_end
        b_mat[2, :2] = f_ref
        brd_iters = it
        if float(np.linalg.norm(residual)) < 1e-13:
            break
        delta = np.linalg.solve(b_mat, -residual)
        x_cur = x_cur + delta[:2]
        t_cur = t_cur + float(delta[2])
    else:
        raise RuntimeError(f"planar bordered Newton did not converge for mu={mu}: res={np.linalg.norm(residual)}")

    xf, m_brd, dphi_dmu = planar_integrate_variational(x_cur, t_cur, mu, with_param_sens=True)
    assert dphi_dmu is not None
    f_end = planar_rhs(xf, mu)
    b_mat[:2, :2] = m_brd - np.eye(2)
    b_mat[:2, 2] = f_end
    b_mat[2, :2] = f_ref
    b_mat[2, 2] = 0.0
    sens_sol = np.linalg.solve(b_mat, np.array([-dphi_dmu[0], -dphi_dmu[1], 0.0]))
    r_star = math.hypot(float(x_cur[0]), float(x_cur[1]))
    dr_dmu = float((x_cur[0] * sens_sol[0] + x_cur[1] * sens_sol[1]) / r_star)
    dt_dmu = float(sens_sol[2])

    triv, mult_brd, align = split_trivial_multiplier(m_brd, planar_rhs(x_cur, mu))

    # 3. Negative control: clock-forced stroboscopic map at fixed T = 2*pi
    _, m_fixed, _ = planar_integrate_variational(np.array([mu, 0.0]), exact_period, mu)
    det_i_minus_m = float(np.linalg.det(np.eye(2) - m_fixed))
    sv_fixed = np.linalg.svd(np.eye(2) - m_fixed, compute_uv=False)

    disagree = max_multiplier_disagreement(mult_sec, mult_brd)
    err_sec = abs(mult_sec[0] - exact_mult)
    err_brd = abs(mult_brd[0] - exact_mult)

    return {
        "name": f"planar_loop_mu_{mu}",
        "mu": mu,
        "exact_multiplier": exact_mult,
        "exact_period": exact_period,
        "r_section": r_cur,
        "period_section": t_sec,
        "r_bordered": r_star,
        "period_bordered": t_cur,
        "trivial_multiplier_bordered": {"re": triv.real, "im": 0.0 if abs(triv.imag) < 1e-13 else triv.imag},
        "trivial_flow_alignment": align,
        "multiplier_section": format_multipliers(mult_sec),
        "multiplier_bordered": format_multipliers(mult_brd),
        "form_disagreement": disagree,
        "closed_form_error_section": float(err_sec),
        "closed_form_error_bordered": float(err_brd),
        "closed_form_error": float(max(err_sec, err_brd)),
        "dr_dmu": dr_dmu,
        "dr_dmu_error": abs(dr_dmu - 1.0),
        "dT_dmu": dt_dmu,
        "dT_dmu_error": abs(dt_dmu),
        "clock_forced_det_I_minus_M": det_i_minus_m,
        "clock_forced_sigma_min": float(sv_fixed[-1]),
        "clock_forced_singular": abs(det_i_minus_m) <= SINGULAR_DET_MAX,
        "bordered_condition": bordered_cond(b_mat),
        "newton_iters_section": sec_iters,
        "newton_iters_bordered": brd_iters,
    }


# ============================================================================
# System 2: Rimless wheel (KA-560, 1-DOF hybrid passive walker)
# ============================================================================


def rimless_closed_form(
    *,
    alpha: float = RIMLESS_ALPHA,
    length_m: float = RIMLESS_L,
    slope_rad: float = RIMLESS_GAMMA,
    g: float = GRAVITY,
) -> dict[str, float]:
    c = math.cos(2.0 * alpha)
    b = (4.0 * g / length_m) * math.sin(alpha) * math.sin(slope_rad)
    omega_sq = (c * c * b) / (1.0 - c * c)
    return {
        "c": c,
        "b": b,
        "omega_star_sq": omega_sq,
        "omega_star": math.sqrt(omega_sq),
        "exact_multiplier": c * c,
    }


def rimless_rhs(x: np.ndarray, length_m: float = RIMLESS_L, g: float = GRAVITY) -> np.ndarray:
    return np.array([float(x[1]), (g / length_m) * math.sin(float(x[0]))], dtype=np.float64)


def rimless_jac(x: np.ndarray, length_m: float = RIMLESS_L, g: float = GRAVITY) -> np.ndarray:
    return np.array([[0.0, 1.0], [(g / length_m) * math.cos(float(x[0])), 0.0]], dtype=np.float64)


def rimless_integrate_var(
    x0: np.ndarray,
    t_end: float,
    length_m: float = RIMLESS_L,
    g: float = GRAVITY,
) -> tuple[np.ndarray, np.ndarray]:
    if t_end == 0.0:
        return x0.copy(), np.eye(2, dtype=np.float64)
    y0 = np.concatenate([x0, np.eye(2).ravel()])

    def ode(_t: float, y: np.ndarray) -> np.ndarray:
        pos = y[:2]
        phi = y[2:6].reshape(2, 2)
        return np.concatenate([rimless_rhs(pos, length_m, g), (rimless_jac(pos, length_m, g) @ phi).ravel()])

    sol = solve_ivp(ode, (0.0, t_end), y0, method="DOP853", rtol=1e-13, atol=1e-15)
    if not sol.success:
        raise RuntimeError(f"rimless DOP853 failed: {sol.message}")
    yf = sol.y[:, -1]
    return yf[:2], yf[2:6].reshape(2, 2)


def rimless_hit_guard(
    x0: np.ndarray,
    theta_hit: float,
    length_m: float = RIMLESS_L,
    g: float = GRAVITY,
) -> tuple[np.ndarray, float, np.ndarray]:
    def ode(_t: float, y: np.ndarray) -> np.ndarray:
        return rimless_rhs(y, length_m, g)

    def guard(_t: float, y: np.ndarray) -> float:
        return float(y[0]) - theta_hit

    guard.terminal = True  # type: ignore[attr-defined]
    guard.direction = 1.0  # type: ignore[attr-defined]

    sol = solve_ivp(ode, (0.0, 5.0), x0, method="DOP853", events=guard, rtol=1e-13, atol=1e-15)
    if not sol.success or len(sol.t_events[0]) == 0:
        raise RuntimeError(f"rimless wheel failed to reach guard from x0={x0.tolist()}")
    t_hit = float(sol.t_events[0][0])
    xf, phi = rimless_integrate_var(x0, t_hit, length_m, g)
    for _ in range(4):
        f_end = rimless_rhs(xf, length_m, g)
        dt = -(xf[0] - theta_hit) / f_end[0]
        t_hit += dt
        xf, phi = rimless_integrate_var(x0, t_hit, length_m, g)
        if abs(dt) < 1e-15:
            break
    return xf, t_hit, phi


def rimless_hybrid_flow_var(
    x0: np.ndarray,
    t_total: float,
    *,
    alpha: float = RIMLESS_ALPHA,
    length_m: float = RIMLESS_L,
    slope_rad: float = RIMLESS_GAMMA,
    g: float = GRAVITY,
    use_saltation: bool = True,
) -> tuple[np.ndarray, np.ndarray, float]:
    """Integrate rimless wheel from interior point x0 across one impact up to total time t_total."""
    theta_minus = slope_rad + alpha
    theta_plus = slope_rad - alpha
    c = math.cos(2.0 * alpha)
    dr = np.array([[0.0, 0.0], [0.0, c]], dtype=np.float64)
    dg = np.array([1.0, 0.0], dtype=np.float64)

    x_minus, t1, phi1 = rimless_hit_guard(x0, theta_minus, length_m, g)
    x_plus = np.array([theta_plus, c * float(x_minus[1])], dtype=np.float64)
    f_minus = rimless_rhs(x_minus, length_m, g)
    f_plus = rimless_rhs(x_plus, length_m, g)
    xi = saltation_matrix(dr, f_minus, f_plus, dg) if use_saltation else dr
    x_end, phi2 = rimless_integrate_var(x_plus, t_total - t1, length_m, g)
    return x_end, phi2 @ xi @ phi1, t1


def run_rimless_wheel(*, omit_saltation: bool = False) -> dict[str, Any]:
    cf = rimless_closed_form()
    theta_plus = RIMLESS_GAMMA - RIMLESS_ALPHA
    theta_minus = RIMLESS_GAMMA + RIMLESS_ALPHA
    c = cf["c"]
    dr = np.array([[0.0, 0.0], [0.0, c]], dtype=np.float64)
    dg = np.array([1.0, 0.0], dtype=np.float64)
    basis = np.array([[0.0], [1.0]], dtype=np.float64)

    # 1. Section form on post-impact surface Sigma = {theta = gamma - alpha}
    omega_cur = 1.35
    sec_iters = 0
    for it in range(1, 30):
        x0 = np.array([theta_plus, omega_cur], dtype=np.float64)
        x_minus, t_sec, phi = rimless_hit_guard(x0, theta_minus)
        x_plus = np.array([theta_plus, c * float(x_minus[1])], dtype=np.float64)
        f_minus = rimless_rhs(x_minus)
        f_plus = rimless_rhs(x_plus)
        xi_exact = saltation_matrix(dr, f_minus, f_plus, dg)
        dp_exact = restrict_to_section(xi_exact @ phi, f_plus, dg, basis)
        res = float(x_plus[1]) - omega_cur
        sec_iters = it
        if abs(res) < 1e-13:
            break
        omega_cur -= res / (float(dp_exact[0, 0]) - 1.0)
    else:
        raise RuntimeError(f"rimless section Newton did not converge: res={res}")

    x0_star = np.array([theta_plus, omega_cur], dtype=np.float64)
    x_minus, t_sec, phi = rimless_hit_guard(x0_star, theta_minus)
    x_plus = np.array([theta_plus, c * float(x_minus[1])], dtype=np.float64)
    f_minus = rimless_rhs(x_minus)
    f_plus = rimless_rhs(x_plus)
    xi_used = dr if omit_saltation else saltation_matrix(dr, f_minus, f_plus, dg)
    m_sec = xi_used @ phi
    dp_sec = restrict_to_section(m_sec, f_plus, dg, basis)
    mult_sec = [complex(float(dp_sec[0, 0]))]

    # Negative control: bare reset Jacobian DR instead of saltation matrix Xi
    dp_nosalt = restrict_to_section(dr @ phi, f_plus, dg, basis)
    mult_nosalt = [complex(float(dp_nosalt[0, 0]))]

    # 2. Bordered form starting from an interior mid-stance point (impact strictly inside (0, T))
    x_mid_seed, _ = rimless_integrate_var(x0_star, 0.5 * t_sec)
    x_ref = x_mid_seed + np.array([0.0, 0.05])
    f_ref = rimless_rhs(x_ref)
    x_cur = x_ref.copy()
    t_cur = t_sec * 1.02
    brd_iters = 0
    b_mat = np.zeros((3, 3), dtype=np.float64)
    for it in range(1, 30):
        xf, m_brd, _ = rimless_hybrid_flow_var(x_cur, t_cur, use_saltation=True)
        f_end = rimless_rhs(xf)
        residual = np.array([xf[0] - x_cur[0], xf[1] - x_cur[1], float(np.dot(x_cur - x_ref, f_ref))])
        b_mat = np.zeros((3, 3), dtype=np.float64)
        b_mat[:2, :2] = m_brd - np.eye(2)
        b_mat[:2, 2] = f_end
        b_mat[2, :2] = f_ref
        brd_iters = it
        if float(np.linalg.norm(residual)) < 1e-13:
            break
        delta = np.linalg.solve(b_mat, -residual)
        x_cur = x_cur + delta[:2]
        t_cur = t_cur + float(delta[2])
    else:
        raise RuntimeError(f"rimless bordered Newton did not converge: res={np.linalg.norm(residual)}")

    xf, m_brd, t_imp = rimless_hybrid_flow_var(x_cur, t_cur, use_saltation=True)
    f_end = rimless_rhs(xf)
    b_mat[:2, :2] = m_brd - np.eye(2)
    b_mat[:2, 2] = f_end
    b_mat[2, :2] = f_ref
    b_mat[2, 2] = 0.0
    triv, mult_brd, align = split_trivial_multiplier(m_brd, rimless_rhs(x_cur))

    disagree = max_multiplier_disagreement(mult_sec, mult_brd)
    nosalt_disagree = max_multiplier_disagreement(mult_nosalt, mult_brd)
    exact_m = cf["exact_multiplier"]
    err_sec = abs(mult_sec[0] - exact_m)
    err_brd = abs(mult_brd[0] - exact_m)

    return {
        "name": "rimless_wheel_8_spokes",
        "spokes": RIMLESS_SPOKES,
        "alpha_rad": RIMLESS_ALPHA,
        "leg_length_m": RIMLESS_L,
        "slope_rad": RIMLESS_GAMMA,
        "gravity_m_s2": GRAVITY,
        "omega_star_sq_exact": cf["omega_star_sq"],
        "omega_star_sq_section": omega_cur * omega_cur,
        "period_section": t_sec,
        "period_bordered": t_cur,
        "impact_time_in_bordered_cycle": t_imp,
        "exact_multiplier": exact_m,
        "trivial_multiplier_bordered": {"re": triv.real, "im": 0.0 if abs(triv.imag) < 1e-13 else triv.imag},
        "trivial_flow_alignment": align,
        "multiplier_section": format_multipliers(mult_sec),
        "multiplier_bordered": format_multipliers(mult_brd),
        "multiplier_section_no_saltation": format_multipliers(mult_nosalt),
        "no_saltation_disagreement": nosalt_disagree,
        "form_disagreement": disagree,
        "closed_form_error_section": float(err_sec),
        "closed_form_error_bordered": float(err_brd),
        "closed_form_error": float(max(err_sec, err_brd)),
        "bordered_condition": bordered_cond(b_mat),
        "newton_iters_section": sec_iters,
        "newton_iters_bordered": brd_iters,
    }


# ============================================================================
# System 3: Compass gait (2-DOF hybrid passive walker, float64 + 48-digit Dec)
# ============================================================================


def compass_gait_mass_cg(
    q: np.ndarray,
    qd: np.ndarray,
    *,
    mh: float = CG_MH,
    m: float = CG_M,
    a: float = CG_A,
    b: float = CG_B,
    g: float = GRAVITY,
) -> tuple[np.ndarray, np.ndarray, np.ndarray]:
    """Return (M(q), C(q, qd)*qd, G(q)) for q = [theta_ns, theta_s] CCW from vertical."""
    l = a + b
    tns, ts = float(q[0]), float(q[1])
    wns, ws = float(qd[0]), float(qd[1])
    delta = ts - tns
    cd = math.cos(delta)
    sd = math.sin(delta)
    m_mat = np.array(
        [
            [m * b * b, -m * l * b * cd],
            [-m * l * b * cd, mh * l * l + m * (l * l + a * a)],
        ],
        dtype=np.float64,
    )
    cor = np.array(
        [
            m * l * b * sd * ws * ws,
            -m * l * b * sd * wns * wns,
        ],
        dtype=np.float64,
    )
    grav = np.array(
        [
            m * g * b * math.sin(tns),
            -(mh * l + m * (a + l)) * g * math.sin(ts),
        ],
        dtype=np.float64,
    )
    return m_mat, cor, grav


def compass_gait_kinetic_energy(x: np.ndarray) -> float:
    q = x[:2]
    qd = x[2:]
    m_mat, _, _ = compass_gait_mass_cg(q, qd)
    return 0.5 * float(qd @ (m_mat @ qd))


def compass_gait_energy(x: np.ndarray) -> float:
    """Total mechanical energy relative to the current stance foot (y = 0 at stance foot)."""
    tns, ts = float(x[0]), float(x[1])
    ke = compass_gait_kinetic_energy(x)
    pe = GRAVITY * ((CG_MH * CG_L + CG_M * (CG_A + CG_L)) * math.cos(ts) - CG_M * CG_B * math.cos(tns))
    return ke + pe


def compass_gait_rhs(x: np.ndarray) -> np.ndarray:
    m_mat, cor, grav = compass_gait_mass_cg(x[:2], x[2:])
    rhs = -(cor + grav)
    det = m_mat[0, 0] * m_mat[1, 1] - m_mat[0, 1] * m_mat[1, 0]
    acc0 = (m_mat[1, 1] * rhs[0] - m_mat[0, 1] * rhs[1]) / det
    acc1 = (-m_mat[1, 0] * rhs[0] + m_mat[0, 0] * rhs[1]) / det
    return np.array([float(x[2]), float(x[3]), acc0, acc1], dtype=np.float64)


def compass_gait_jac_x(x: np.ndarray) -> np.ndarray:
    """Exact analytic 4x4 state Jacobian df/dx for compass gait swing ODE."""
    tns, ts, wns, ws = float(x[0]), float(x[1]), float(x[2]), float(x[3])
    delta = ts - tns
    cd = math.cos(delta)
    sd = math.sin(delta)
    mlb = CG_M * CG_L * CG_B
    m_mat, cor, grav = compass_gait_mass_cg(x[:2], x[2:])
    qdd = np.linalg.solve(m_mat, -(cor + grav))

    # dM/d(tns) and dM/d(ts)
    dm_ddelta = np.array([[0.0, mlb * sd], [mlb * sd, 0.0]], dtype=np.float64)
    dm_dtns = -dm_ddelta
    dm_dts = dm_ddelta

    # d(cor + grav)/dq
    dcor_ddelta = np.array([mlb * cd * ws * ws, -mlb * cd * wns * wns], dtype=np.float64)
    dr_dtns = -dcor_ddelta + np.array([CG_M * GRAVITY * CG_B * math.cos(tns), 0.0])
    dr_dts = dcor_ddelta + np.array([0.0, -(CG_MH * CG_L + CG_M * (CG_A + CG_L)) * GRAVITY * math.cos(ts)])

    # d(cor)/dqd
    dr_dwns = np.array([0.0, -2.0 * mlb * sd * wns], dtype=np.float64)
    dr_dws = np.array([2.0 * mlb * sd * ws, 0.0], dtype=np.float64)

    # M * d(qdd)/dz = -dM/dz * qdd - d(cor+grav)/dz
    dqdd = np.column_stack(
        [
            np.linalg.solve(m_mat, -(dm_dtns @ qdd + dr_dtns)),
            np.linalg.solve(m_mat, -(dm_dts @ qdd + dr_dts)),
            np.linalg.solve(m_mat, -dr_dwns),
            np.linalg.solve(m_mat, -dr_dws),
        ]
    )
    jac = np.zeros((4, 4), dtype=np.float64)
    jac[0, 2] = 1.0
    jac[1, 3] = 1.0
    jac[2:, :] = dqdd
    return jac


def compass_gait_impact_matrices(two_alpha: float) -> tuple[np.ndarray, np.ndarray]:
    """Plastic heel-strike angular-momentum matrices (Q^+, Q^-) for 2*alpha = theta_ns^- - theta_s^-."""
    c2a = math.cos(two_alpha)
    mh, m, a, b, l = CG_MH, CG_M, CG_A, CG_B, CG_L
    q_minus = np.array(
        [
            [0.0, -m * a * b],
            [-m * a * b, (mh * l * l + 2.0 * m * a * l) * c2a - m * a * b],
        ],
        dtype=np.float64,
    )
    q_plus = np.array(
        [
            [m * b * b, -m * b * l * c2a],
            [m * b * (b - l * c2a), m * l * (l - b * c2a) + m * a * a + mh * l * l],
        ],
        dtype=np.float64,
    )
    return q_plus, q_minus


def compass_gait_reset_and_jac(x_minus: np.ndarray) -> tuple[np.ndarray, np.ndarray]:
    """Heel-strike reset R(x^-) (leg swap + momentum map) and its exact analytic 4x4 Jacobian DR."""
    tns, ts, wns, ws = float(x_minus[0]), float(x_minus[1]), float(x_minus[2]), float(x_minus[3])
    two_alpha = tns - ts
    s2a = math.sin(two_alpha)
    qp, qm = compass_gait_impact_matrices(two_alpha)
    qd_minus = np.array([wns, ws], dtype=np.float64)
    qd_plus = np.linalg.solve(qp, qm @ qd_minus)
    x_plus = np.array([ts, tns, qd_plus[0], qd_plus[1]], dtype=np.float64)

    mh, m, a, b, l = CG_MH, CG_M, CG_A, CG_B, CG_L
    dqm_d2a = np.array([[0.0, 0.0], [0.0, -(mh * l * l + 2.0 * m * a * l) * s2a]], dtype=np.float64)
    dqp_d2a = np.array([[0.0, m * b * l * s2a], [m * b * l * s2a, m * l * b * s2a]], dtype=np.float64)
    dqdp_d2a = np.linalg.solve(qp, dqm_d2a @ qd_minus - dqp_d2a @ qd_plus)
    dqdp_dqdm = np.linalg.solve(qp, qm)

    dr = np.zeros((4, 4), dtype=np.float64)
    dr[0, 1] = 1.0
    dr[1, 0] = 1.0
    dr[2:, 0] = dqdp_d2a
    dr[2:, 1] = -dqdp_d2a
    dr[2:, 2:] = dqdp_dqdm
    return x_plus, dr


def compass_gait_guard(x: np.ndarray) -> float:
    return float(x[0] + x[1] + 2.0 * CG_GAMMA)


COMPASS_DG = np.array([1.0, 1.0, 0.0, 0.0], dtype=np.float64)


def compass_gait_integrate_var(x0: np.ndarray, t_end: float) -> tuple[np.ndarray, np.ndarray]:
    if t_end == 0.0:
        return x0.copy(), np.eye(4, dtype=np.float64)
    y0 = np.concatenate([x0, np.eye(4).ravel()])

    def ode(_t: float, y: np.ndarray) -> np.ndarray:
        st = y[:4]
        phi = y[4:20].reshape(4, 4)
        return np.concatenate([compass_gait_rhs(st), (compass_gait_jac_x(st) @ phi).ravel()])

    sol = solve_ivp(ode, (0.0, t_end), y0, method="DOP853", rtol=1e-13, atol=1e-15)
    if not sol.success:
        raise RuntimeError(f"compass gait DOP853 failed: {sol.message}")
    yf = sol.y[:, -1]
    return yf[:4], yf[4:20].reshape(4, 4)


def compass_gait_hit_guard(x0: np.ndarray, min_time: float = 0.15) -> tuple[np.ndarray, float, np.ndarray]:
    def ode(_t: float, y: np.ndarray) -> np.ndarray:
        return compass_gait_rhs(y)

    def guard(t: float, y: np.ndarray) -> float:
        # Ignore launch from post-impact surface and mid-stance scuffing (require theta_s < -gamma - 0.05).
        if t < min_time or y[1] > (-CG_GAMMA - 0.05):
            return 1.0
        return compass_gait_guard(y)

    guard.terminal = True  # type: ignore[attr-defined]
    guard.direction = -1.0  # type: ignore[attr-defined]

    sol = solve_ivp(ode, (0.0, 2.5), x0, method="DOP853", events=guard, rtol=1e-13, atol=1e-15)
    if not sol.success or len(sol.t_events[0]) == 0:
        raise RuntimeError(f"compass gait guard missed from x0={x0.tolist()}")
    t_hit = float(sol.t_events[0][0])
    xf, phi = compass_gait_integrate_var(x0, t_hit)
    for _ in range(5):
        f_end = compass_gait_rhs(xf)
        g_val = compass_gait_guard(xf)
        dg_dt = float(np.dot(COMPASS_DG, f_end))
        dt = -g_val / dg_dt
        t_hit += dt
        xf, phi = compass_gait_integrate_var(x0, t_hit)
        if abs(dt) < 1e-15 and abs(g_val) < 1e-15:
            break
    return xf, t_hit, phi


def compass_gait_hybrid_flow_var(
    x0: np.ndarray,
    t_total: float,
    *,
    use_saltation: bool = True,
) -> tuple[np.ndarray, np.ndarray, float]:
    """Integrate compass gait from interior mid-stance point x0 across one heel-strike to t_total."""
    x_minus, t1, phi1 = compass_gait_hit_guard(x0, min_time=0.05)
    x_plus, dr = compass_gait_reset_and_jac(x_minus)
    f_minus = compass_gait_rhs(x_minus)
    f_plus = compass_gait_rhs(x_plus)
    xi = saltation_matrix(dr, f_minus, f_plus, COMPASS_DG) if use_saltation else dr
    x_end, phi2 = compass_gait_integrate_var(x_plus, t_total - t1)
    return x_end, phi2 @ xi @ phi1, t1


# ============================================================================
# Independent 48-digit extended-precision reference for compass gait (stdlib Decimal)
# ============================================================================


def _dec_pi() -> Decimal:
    """Machin-like formula for pi accurate to full current Decimal precision."""
    def atan(x: Decimal) -> Decimal:
        x2 = x * x
        term = x
        total = x
        k = 1
        while True:
            term = -term * x2
            add = term / (2 * k + 1)
            new_total = total + add
            if new_total == total:
                break
            total = new_total
            k += 1
        return total

    return Decimal(4) * (Decimal(4) * atan(Decimal(1) / Decimal(5)) - atan(Decimal(1) / Decimal(239)))


def _dec_sin_cos(x: Decimal) -> tuple[Decimal, Decimal]:
    """Compute (sin(x), cos(x)) for |x| <= 2 to full current Decimal precision."""
    x2 = x * x
    s_term = x
    c_term = Decimal(1)
    s_sum = s_term
    c_sum = c_term
    k = 1
    while True:
        c_term = -c_term * x2 / Decimal((2 * k - 1) * (2 * k))
        s_term = -s_term * x2 / Decimal((2 * k) * (2 * k + 1))
        new_c = c_sum + c_term
        new_s = s_sum + s_term
        if new_c == c_sum and new_s == s_sum:
            return new_s, new_c
        c_sum = new_c
        s_sum = new_s
        k += 1


def _cg_rhs_dec(x: list[Decimal], g_dec: Decimal) -> list[Decimal]:
    tns, ts, wns, ws = x
    mh = Decimal(10)
    m = Decimal(5)
    a = Decimal("0.5")
    b = Decimal("0.5")
    l = Decimal(1)
    s_d, c_d = _dec_sin_cos(ts - tns)
    s_ns, _ = _dec_sin_cos(tns)
    s_s, _ = _dec_sin_cos(ts)
    mlb = m * l * b
    m00 = m * b * b
    m01 = -mlb * c_d
    m11 = mh * l * l + m * (l * l + a * a)
    r0 = -(mlb * s_d * ws * ws + m * g_dec * b * s_ns)
    r1 = -(-mlb * s_d * wns * wns - (mh * l + m * (a + l)) * g_dec * s_s)
    det = m00 * m11 - m01 * m01
    a0 = (m11 * r0 - m01 * r1) / det
    a1 = (-m01 * r0 + m00 * r1) / det
    return [wns, ws, a0, a1]


def _cg_reset_dec(x_minus: list[Decimal]) -> list[Decimal]:
    tns, ts, wns, ws = x_minus
    mh = Decimal(10)
    m = Decimal(5)
    a = Decimal("0.5")
    b = Decimal("0.5")
    l = Decimal(1)
    _, c2a = _dec_sin_cos(tns - ts)
    mab = m * a * b
    qm01 = -mab
    qm10 = -mab
    qm11 = (mh * l * l + Decimal(2) * m * a * l) * c2a - mab
    qp00 = m * b * b
    qp01 = -m * b * l * c2a
    qp10 = m * b * (b - l * c2a)
    qp11 = m * l * (l - b * c2a) + m * a * a + mh * l * l
    rhs0 = qm01 * ws
    rhs1 = qm10 * wns + qm11 * ws
    det = qp00 * qp11 - qp01 * qp10
    wns_p = (qp11 * rhs0 - qp01 * rhs1) / det
    ws_p = (-qp10 * rhs0 + qp00 * rhs1) / det
    return [ts, tns, wns_p, ws_p]


def _gbs_step_dec(
    x0: list[Decimal],
    h_macro: Decimal,
    g_dec: Decimal,
    tol: Decimal,
    seq: tuple[int, ...] = (2, 4, 6, 8, 10, 12, 14, 16),
) -> list[Decimal]:
    """Gragg-Bulirsch-Stoer polynomial extrapolation step in arbitrary-precision Decimal."""
    n = len(x0)
    f0 = _cg_rhs_dec(x0, g_dec)
    table: list[list[list[Decimal]]] = []
    h_vals: list[Decimal] = []

    for k, m_steps in enumerate(seq):
        hs = h_macro / Decimal(m_steps)
        hs2 = hs + hs
        ym = list(x0)
        yc = [x0[i] + hs * f0[i] for i in range(n)]
        for _ in range(1, m_steps):
            fc = _cg_rhs_dec(yc, g_dec)
            yn = [ym[i] + hs2 * fc[i] for i in range(n)]
            ym = yc
            yc = yn
        fe = _cg_rhs_dec(yc, g_dec)
        est = [(ym[i] + yc[i] + hs * fe[i]) * Decimal("0.5") for i in range(n)]
        h_vals.append(hs * hs)
        row = [est]
        for j in range(1, k + 1):
            ratio = h_vals[k - j] / h_vals[k] - Decimal(1)
            prev_l = row[j - 1]
            prev_u = table[k - 1][j - 1]
            extrap = [prev_l[i] + (prev_l[i] - prev_u[i]) / ratio for i in range(n)]
            row.append(extrap)
        table.append(row)
        if k >= 2:
            err = max(abs(row[k][i] - row[k - 1][i]) for i in range(n))
            if err <= tol:
                return row[k]
    # Subdivide if a single macro step did not meet tolerance.
    half = h_macro * Decimal("0.5")
    mid = _gbs_step_dec(x0, half, g_dec, tol, seq)
    return _gbs_step_dec(mid, half, g_dec, tol, seq)


def _cg_integrate_dec(x0: list[Decimal], t_end: Decimal, g_dec: Decimal, n_macro: int = 12) -> list[Decimal]:
    if t_end == 0:
        return list(x0)
    tol = Decimal("1e-36")
    h = t_end / Decimal(n_macro)
    cur = list(x0)
    for _ in range(n_macro):
        cur = _gbs_step_dec(cur, h, g_dec, tol)
    return cur


def _cg_return_map_dec(
    s_coords: list[Decimal],
    t_guess: Decimal,
    gamma_dec: Decimal,
    g_dec: Decimal,
) -> tuple[list[Decimal], Decimal]:
    """Extended-precision return map on reduced post-impact coords (theta_s^+, omega_ns^+, omega_s^+).

    Locates heel-strike guard g(q) = theta_ns + theta_s + 2*gamma = 0 by strict bisection to <= 1e-26 s.
    """
    ts, wns, ws = s_coords
    two_g = Decimal(2) * gamma_dec
    x0 = [-ts - two_g, ts, wns, ws]

    # Step close to heel strike, then bracket strictly and bisect to <= 1e-26 s.
    dt_br = Decimal("1e-3")
    t_base = t_guess - dt_br
    if t_base <= 0:
        raise RuntimeError(f"invalid heel-strike guess t_guess={t_guess}")
    x_base = _cg_integrate_dec(x0, t_base, g_dec, n_macro=10)
    g_lo = x_base[0] + x_base[1] + two_g
    t_lo = Decimal(0)
    t_hi = Decimal(2) * dt_br
    for _ in range(100):
        if g_lo > 0:
            break
        t_base -= Decimal("5e-3")
        if t_base <= 0:
            raise RuntimeError("failed bracketing compass-gait guard below heel strike (t_base <= 0)")
        x_base = _cg_integrate_dec(x0, t_base, g_dec, n_macro=10)
        g_lo = x_base[0] + x_base[1] + two_g
    else:
        raise RuntimeError("failed bracketing compass-gait guard below heel strike within 100 steps")

    x_hi = _gbs_step_dec(x_base, t_hi, g_dec, Decimal("1e-36"))
    g_hi = x_hi[0] + x_hi[1] + two_g
    for _ in range(100):
        if g_hi < 0:
            break
        t_hi += Decimal("5e-3")
        x_hi = _gbs_step_dec(x_base, t_hi, g_dec, Decimal("1e-36"))
        g_hi = x_hi[0] + x_hi[1] + two_g
    else:
        raise RuntimeError("failed bracketing compass-gait guard above heel strike within 100 steps")

    # Strict bisection of event time to <= CG_EXT_BISECT_TOL (1e-26 s < 1e-25 s requirement).
    tol_int = Decimal("1e-36")
    x_lo_state = x_base
    while (t_hi - t_lo) > CG_EXT_BISECT_TOL:
        dt_half = (t_hi - t_lo) * Decimal("0.5")
        t_mid = t_lo + dt_half
        x_mid = _gbs_step_dec(x_lo_state, dt_half, g_dec, tol_int)
        g_mid = x_mid[0] + x_mid[1] + two_g
        if g_mid > 0:
            t_lo = t_mid
            x_lo_state = x_mid
        else:
            t_hi = t_mid

    x_hit = _gbs_step_dec(x_lo_state, (t_hi - t_lo) * Decimal("0.5"), g_dec, tol_int)
    t_hit = t_base + (t_lo + t_hi) * Decimal("0.5")
    x_plus = _cg_reset_dec(x_hit)
    return [x_plus[1], x_plus[2], x_plus[3]], t_hit


def _solve_linear_dec(a_mat: list[list[Decimal]], b_vec: list[Decimal]) -> list[Decimal]:
    n = len(b_vec)
    aug = [list(a_mat[i]) + [b_vec[i]] for i in range(n)]
    for col in range(n):
        piv = max(range(col, n), key=lambda r: abs(aug[r][col]))
        aug[col], aug[piv] = aug[piv], aug[col]
        pv = aug[col][col]
        for r in range(col + 1, n):
            fac = aug[r][col] / pv
            for c in range(col, n + 1):
                aug[r][c] -= fac * aug[col][c]
    sol = [Decimal(0)] * n
    for r in range(n - 1, -1, -1):
        s = aug[r][n] - sum((aug[r][c] * sol[c] for c in range(r + 1, n)), Decimal(0))
        sol[r] = s / aug[r][r]
    return sol


def compass_gait_extended_precision_reference(
    s_seed: np.ndarray,
    t_seed: float,
) -> dict[str, Any]:
    """Independent 48-digit Decimal reference: refine fixed point + central-difference Jacobian."""
    with localcontext() as ctx:
        ctx.prec = CG_EXT_DIGITS
        pi_dec = _dec_pi()
        gamma_dec = Decimal(3) * pi_dec / Decimal(180)
        g_dec = Decimal("9.81")
        s_cur = [Decimal(repr(float(v))) for v in s_seed]
        t_cur = Decimal(repr(float(t_seed)))

        # Two Newton refinements in extended precision starting from the float64 fixed point
        # brings the fixed point to ~1e-30 residual.
        eps_newton = Decimal("1e-12")
        for _ in range(2):
            p0, t_cur = _cg_return_map_dec(s_cur, t_cur, gamma_dec, g_dec)
            res = [p0[i] - s_cur[i] for i in range(3)]
            if max(abs(r) for r in res) < Decimal("1e-26"):
                break
            jac = [[Decimal(0)] * 3 for _ in range(3)]
            for j in range(3):
                sp = list(s_cur)
                sm = list(s_cur)
                sp[j] += eps_newton
                sm[j] -= eps_newton
                pp, _ = _cg_return_map_dec(sp, t_cur, gamma_dec, g_dec)
                pm, _ = _cg_return_map_dec(sm, t_cur, gamma_dec, g_dec)
                for i in range(3):
                    jac[i][j] = (pp[i] - pm[i]) / (Decimal(2) * eps_newton)
            a_mat = [[jac[i][j] - (Decimal(1) if i == j else Decimal(0)) for j in range(3)] for i in range(3)]
            step = _solve_linear_dec(a_mat, [-r for r in res])
            s_cur = [s_cur[i] + step[i] for i in range(3)]

        p_star, t_star = _cg_return_map_dec(s_cur, t_cur, gamma_dec, g_dec)
        fp_residual = max(abs(p_star[i] - s_cur[i]) for i in range(3))

        # Final central-difference 3x3 return-map Jacobian in 48-digit arithmetic.
        h_fd = CG_EXT_FD_STEP
        jac_dec = [[Decimal(0)] * 3 for _ in range(3)]
        for j in range(3):
            sp = list(s_cur)
            sm = list(s_cur)
            sp[j] += h_fd
            sm[j] -= h_fd
            pp, _ = _cg_return_map_dec(sp, t_star, gamma_dec, g_dec)
            pm, _ = _cg_return_map_dec(sm, t_star, gamma_dec, g_dec)
            for i in range(3):
                jac_dec[i][j] = (pp[i] - pm[i]) / (Decimal(2) * h_fd)

        jac_f64 = np.array([[float(jac_dec[i][j]) for j in range(3)] for i in range(3)], dtype=np.float64)
        eigvals = sort_complex_multipliers([complex(z) for z in np.linalg.eigvals(jac_f64)])

        return {
            "precision_digits": CG_EXT_DIGITS,
            "event_bisection_tol_s": str(CG_EXT_BISECT_TOL),
            "central_diff_step": str(h_fd),
            "fixed_point_reduced_str": [f"{v:.32f}" for v in s_cur],
            "period_str": f"{t_star:.32f}",
            "fixed_point_residual_str": f"{fp_residual:.3e}",
            "jacobian_3x3_str": [[f"{jac_dec[i][j]:.22f}" for j in range(3)] for i in range(3)],
            "multipliers": eigvals,
        }


def run_compass_gait(*, omit_saltation: bool = False) -> dict[str, Any]:
    # Classic Goswami (1998) gamma=3 deg benchmark initial seed on post-impact surface
    # theta_ns^+ = -theta_s^+ - 2*gamma. Run 3 passive steps first to settle inside the basin.
    raw_seed = np.array([0.2187, -1.490, -1.090], dtype=np.float64)
    s_cur = raw_seed.copy()
    for _ in range(3):
        x0 = np.array([-s_cur[0] - 2.0 * CG_GAMMA, s_cur[0], s_cur[1], s_cur[2]], dtype=np.float64)
        xm, _, _ = compass_gait_hit_guard(x0)
        xp, _ = compass_gait_reset_and_jac(xm)
        s_cur = np.array([xp[1], xp[2], xp[3]], dtype=np.float64)
    s_seed = s_cur.copy()

    # Tangent map embedding R^3 (theta_s, omega_ns, omega_s) -> T_x Sigma (theta_ns = -theta_s - 2*gamma)
    embed = np.array(
        [
            [-1.0, 0.0, 0.0],
            [1.0, 0.0, 0.0],
            [0.0, 1.0, 0.0],
            [0.0, 0.0, 1.0],
        ],
        dtype=np.float64,
    )
    select = np.array(
        [
            [0.0, 1.0, 0.0, 0.0],
            [0.0, 0.0, 1.0, 0.0],
            [0.0, 0.0, 0.0, 1.0],
        ],
        dtype=np.float64,
    )
    ortho_basis = orthonormal_tangent_basis(COMPASS_DG)

    # 1. Section form: Newton on post-impact surface Sigma = {theta_ns + theta_s + 2*gamma = 0}
    sec_iters = 0
    for it in range(1, 30):
        x0 = np.array([-s_cur[0] - 2.0 * CG_GAMMA, s_cur[0], s_cur[1], s_cur[2]], dtype=np.float64)
        x_minus, t_sec, phi = compass_gait_hit_guard(x0)
        x_plus, dr = compass_gait_reset_and_jac(x_minus)
        f_minus = compass_gait_rhs(x_minus)
        f_plus = compass_gait_rhs(x_plus)
        xi_exact = saltation_matrix(dr, f_minus, f_plus, COMPASS_DG)
        proj = section_projection(f_plus, COMPASS_DG)
        dp_red = select @ (proj @ (xi_exact @ phi)) @ embed
        res = np.array([x_plus[1], x_plus[2], x_plus[3]]) - s_cur
        sec_iters = it
        if float(np.linalg.norm(res)) < 1e-13:
            break
        s_cur = s_cur + np.linalg.solve(dp_red - np.eye(3), -res)
    else:
        raise RuntimeError(f"compass-gait section Newton did not converge: res={np.linalg.norm(res)}")

    x0_star = np.array([-s_cur[0] - 2.0 * CG_GAMMA, s_cur[0], s_cur[1], s_cur[2]], dtype=np.float64)
    x_minus, t_sec, phi = compass_gait_hit_guard(x0_star)
    x_plus, dr = compass_gait_reset_and_jac(x_minus)
    f_minus = compass_gait_rhs(x_minus)
    f_plus = compass_gait_rhs(x_plus)
    e_start = compass_gait_energy(x0_star)
    e_pre = compass_gait_energy(x_minus)
    ke_pre = compass_gait_kinetic_energy(x_minus)
    ke_post = compass_gait_kinetic_energy(x_plus)
    e_post = compass_gait_energy(x_plus)

    xi_used = dr if omit_saltation else saltation_matrix(dr, f_minus, f_plus, COMPASS_DG)
    dp_sec_ortho = restrict_to_section(xi_used @ phi, f_plus, COMPASS_DG, ortho_basis)
    mult_sec = sort_complex_multipliers([complex(z) for z in np.linalg.eigvals(dp_sec_ortho)])

    # Negative control: bare reset Jacobian DR without saltation
    dp_nosalt = restrict_to_section(dr @ phi, f_plus, COMPASS_DG, ortho_basis)
    mult_nosalt = sort_complex_multipliers([complex(z) for z in np.linalg.eigvals(dp_nosalt)])

    # 2. Bordered form on (x, T) anchored at interior mid-stance phase (impact strictly inside (0, T))
    x_mid_seed, _ = compass_gait_integrate_var(x0_star, 0.5 * t_sec)
    x_ref = x_mid_seed + np.array([0.002, -0.002, 0.005, -0.003])
    f_ref = compass_gait_rhs(x_ref)
    x_cur = x_ref.copy()
    t_cur = t_sec * 1.005
    brd_iters = 0
    b_mat = np.zeros((5, 5), dtype=np.float64)
    for it in range(1, 30):
        xf, m_brd, _ = compass_gait_hybrid_flow_var(x_cur, t_cur, use_saltation=True)
        f_end = compass_gait_rhs(xf)
        residual = np.concatenate([xf - x_cur, [float(np.dot(x_cur - x_ref, f_ref))]])
        b_mat = np.zeros((5, 5), dtype=np.float64)
        b_mat[:4, :4] = m_brd - np.eye(4)
        b_mat[:4, 4] = f_end
        b_mat[4, :4] = f_ref
        brd_iters = it
        if float(np.linalg.norm(residual)) < 1e-13:
            break
        delta = np.linalg.solve(b_mat, -residual)
        x_cur = x_cur + delta[:4]
        t_cur = t_cur + float(delta[4])
    else:
        raise RuntimeError(f"compass-gait bordered Newton did not converge: res={np.linalg.norm(residual)}")

    xf, m_brd, t_imp = compass_gait_hybrid_flow_var(x_cur, t_cur, use_saltation=True)
    f_end = compass_gait_rhs(xf)
    b_mat[:4, :4] = m_brd - np.eye(4)
    b_mat[:4, 4] = f_end
    b_mat[4, :4] = f_ref
    b_mat[4, 4] = 0.0
    triv, mult_brd, align = split_trivial_multiplier(m_brd, compass_gait_rhs(x_cur))

    # 3. Independent 48-digit extended-precision reference
    ext_ref = compass_gait_extended_precision_reference(s_cur, t_sec)
    mult_ref = ext_ref["multipliers"]

    disagree_forms = max_multiplier_disagreement(mult_sec, mult_brd)
    disagree_sec_ref = max_multiplier_disagreement(mult_sec, mult_ref)
    disagree_brd_ref = max_multiplier_disagreement(mult_brd, mult_ref)
    nosalt_disagree = max_multiplier_disagreement(mult_nosalt, mult_brd)

    return {
        "name": "compass_gait_3deg",
        "params": {
            "hip_mass_kg": CG_MH,
            "leg_mass_kg": CG_M,
            "leg_length_m": CG_L,
            "com_from_foot_a_m": CG_A,
            "com_from_hip_b_m": CG_B,
            "slope_deg": CG_GAMMA_DEG,
            "gravity_m_s2": GRAVITY,
        },
        "basin_seed_raw": [float(v) for v in raw_seed],
        "basin_seed_after_3_steps": [float(v) for v in s_seed],
        "fixed_point_post_impact": [float(v) for v in x0_star],
        "period_section": t_sec,
        "period_bordered": t_cur,
        "impact_time_in_bordered_cycle": t_imp,
        "swing_energy_drift_J": abs(e_pre - e_start),
        "stride_energy_closure_J": abs(e_post - e_start),
        "impact_energy_loss_J": ke_pre - ke_post,
        "trivial_multiplier_bordered": {"re": triv.real, "im": 0.0 if abs(triv.imag) < 1e-13 else triv.imag},
        "trivial_flow_alignment": align,
        "multiplier_section": format_multipliers(mult_sec),
        "multiplier_bordered": format_multipliers(mult_brd),
        "multiplier_extended_precision_ref": format_multipliers(mult_ref),
        "multiplier_section_no_saltation": format_multipliers(mult_nosalt),
        "no_saltation_disagreement": nosalt_disagree,
        "form_disagreement": disagree_forms,
        "ref_disagreement_section": disagree_sec_ref,
        "ref_disagreement_bordered": disagree_brd_ref,
        "extended_precision_reference": {
            k: v for k, v in ext_ref.items() if k != "multipliers"
        },
        "bordered_condition": bordered_cond(b_mat),
        "newton_iters_section": sec_iters,
        "newton_iters_bordered": brd_iters,
    }


def run_pilot(variant: str = "none") -> dict[str, Any]:
    repo_root = Path(__file__).resolve().parents[3]
    proto_path = repo_root / PROTOCOL_REL
    proto_blake3 = f"blake3:{compute_blake3_hex(proto_path)}"
    omit_saltation = variant == "omit_saltation"

    planar_results = [run_planar_case(mu) for mu in PLANAR_MUS]
    rimless_result = run_rimless_wheel(omit_saltation=omit_saltation)
    compass_result = run_compass_gait(omit_saltation=omit_saltation)

    max_form_disagreement = max(
        [r["form_disagreement"] for r in planar_results]
        + [rimless_result["form_disagreement"], compass_result["form_disagreement"]]
    )
    max_planar_closed_err = max(r["closed_form_error"] for r in planar_results)
    max_planar_param_err = max(
        max(r["dr_dmu_error"], r["dT_dmu_error"]) for r in planar_results
    )
    max_planar_det = max(abs(r["clock_forced_det_I_minus_M"]) for r in planar_results)
    rimless_closed_err = rimless_result["closed_form_error"]
    compass_ref_err = max(
        compass_result["ref_disagreement_section"],
        compass_result["ref_disagreement_bordered"],
    )

    ctrl_clock_forced_singular = all(r["clock_forced_singular"] for r in planar_results)
    ctrl_no_saltation_rimless = rimless_result["no_saltation_disagreement"] > FORM_DISAGREEMENT_MAX
    ctrl_no_saltation_compass = compass_result["no_saltation_disagreement"] > FORM_DISAGREEMENT_MAX
    controls_ok = (
        ctrl_clock_forced_singular
        and ctrl_no_saltation_rimless
        and ctrl_no_saltation_compass
    )

    falsifier_tripped = (
        max_form_disagreement > FORM_DISAGREEMENT_MAX
        or max_planar_closed_err > CLOSED_FORM_ERROR_MAX
        or max_planar_param_err > CLOSED_FORM_ERROR_MAX
        or rimless_closed_err > CLOSED_FORM_ERROR_MAX
        or compass_ref_err > FORM_DISAGREEMENT_MAX
    )
    if falsifier_tripped:
        verdict = "falsifier-holds"
    elif not controls_ok:
        verdict = "inconclusive"
    else:
        verdict = "falsifier-rejected"

    env_suffix = "" if _scipy_solve_ivp is not None else " (numpy-dopri5)"
    return {
        "schema": "frob.pilot.free-period/1",
        "pilot_id": PILOT_ID,
        "bead": BEAD_ID,
        "variant": variant,
        "protocol_path": PROTOCOL_REL,
        "protocol_blake3": proto_blake3,
        "environment": f"{platform.system()}-{platform.machine()}; Python {platform.python_version()}{env_suffix}",
        "verdict": verdict,
        "thresholds": {
            "form_disagreement_max": FORM_DISAGREEMENT_MAX,
            "closed_form_error_max": CLOSED_FORM_ERROR_MAX,
            "singular_det_max": SINGULAR_DET_MAX,
        },
        "summary": {
            "max_form_disagreement": max_form_disagreement,
            "max_planar_closed_form_error": max_planar_closed_err,
            "max_planar_param_sens_error": max_planar_param_err,
            "max_planar_clock_forced_det": max_planar_det,
            "rimless_closed_form_error": rimless_closed_err,
            "compass_max_ref_disagreement": compass_ref_err,
            "controls_passed": controls_ok,
        },
        "controls": {
            "clock_forced_singular_all_mu": ctrl_clock_forced_singular,
            "no_saltation_rimless_disagreement": rimless_result["no_saltation_disagreement"],
            "no_saltation_rimless_caught": ctrl_no_saltation_rimless,
            "no_saltation_compass_disagreement": compass_result["no_saltation_disagreement"],
            "no_saltation_compass_caught": ctrl_no_saltation_compass,
        },
        "planar_loop": planar_results,
        "rimless_wheel": rimless_result,
        "compass_gait": compass_result,
    }


def main() -> int:
    ap = argparse.ArgumentParser(description="PILOT-FREEPERIOD-01 autonomous periodic-orbit runner")
    ap.add_argument("--variant", default="none", choices=("none", "omit_saltation"))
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
