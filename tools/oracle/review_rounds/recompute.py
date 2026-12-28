#!/usr/bin/env python3
"""Deterministic recomputation oracle for N00-30 (Round A thesis, Round B KA-001..032 & math
counterexamples, Round D hypotheses, and pre-Round-B planted process-control checks).

Pure Python 3 stdlib; determinism class D0.
"""
from __future__ import annotations

import argparse
import json
import math
import re
import sys
from fractions import Fraction
from pathlib import Path
from typing import Any


def recompute_ka_u00() -> list[dict[str, Any]]:
    """Recompute quantitative known answers across KA-001..KA-032 from first principles."""
    checks: list[dict[str, Any]] = []

    def rec(ka: str, name: str, expected: str, observed: str, ok: bool, note: str = "") -> None:
        checks.append({
            "ka": ka,
            "name": name,
            "expected": expected,
            "observed": observed,
            "ok": ok,
            "note": note,
        })

    # KA-001: 842.8 / 575.7 = 8428/5757
    r001 = Fraction(8428, 5757)
    rec("KA-001", "solver_ceiling_exact", "8428/5757", f"{r001.numerator}/{r001.denominator}",
        r001 == Fraction(8428, 5757) and abs(float(r001) - 1.46) <= 0.005,
        "T_comp/T_res = 842.8/575.7; T_spec/T_res = 610.1/575.7 = 6101/5757 != 1.464 (B1-01)")

    # KA-002: exact 97.5% Clopper-Pearson (tail=0.0125, band=+-0.05) -> n=64 unreachable, n=86 first tie
    u64 = 1.0 - (0.0125 ** (1.0 / 64.0))
    u85 = 1.0 - (0.0125 ** (1.0 / 85.0))
    u86 = 1.0 - (0.0125 ** (1.0 / 86.0))
    n95 = math.ceil(math.log(0.025) / math.log(0.95))
    rec("KA-002", "fixed_n_tie_threshold", "86", str(math.ceil(math.log(0.0125) / math.log(0.95))),
        u64 > 0.05 and u85 > 0.05 and u86 <= 0.05 and n95 == 72,
        "97.5% CP tail=0.0125 gives n=86; 95% tail=0.025 gives n=72 (B1-08)")

    # KA-003: SE(2) exponential at theta=32 rad, v_L=1, v_R=1+6e-13, track=0.5
    theta0 = 32.0
    v_l = 1.0
    v_r = 1.0 + 6e-13
    track = 0.5
    v_lin = 0.5 * (v_l + v_r)
    omega = (v_r - v_l) / track
    # Exact SE(2) exponential over T=1 s using sinc/half-angle chord
    dtheta = omega * 1.0
    half = 0.5 * dtheta
    chord = 1.0 if half == 0.0 else math.sin(half) / half
    dx = v_lin * chord * math.cos(theta0 + half)
    dy = v_lin * chord * math.sin(theta0 + half)
    # Defective curved branch at dt=1/400 vs dt=1.0
    dt_small = 1.0 / 400.0
    curved_rounds_zero_at_small_dt = (theta0 + omega * dt_small == theta0)
    curved_nonzero_at_1s = (theta0 + omega * 1.0 != theta0)
    rec("KA-003", "planar_drive_se2_and_dt", "(0.834, 0.551)", f"({dx:.6f}, {dy:.6f})",
        abs(dx - 0.834223) < 1e-5 and abs(dy - 0.551427) < 1e-5
        and curved_rounds_zero_at_small_dt and curved_nonzero_at_1s,
        "curved branch rounds to 0 only at dt=1/400 s, NOT dt=1 s (B1-02)")

    # KA-006: central finite difference cancellation at h=1e-6 vs h=1e-2 in IEEE-754 f64
    def loss_q(b: float) -> float:
        # 4-sample quadratic critic loss 0.5 * mean((v_i + b - r_i)^2) with V-R = -0.2
        vals = (0.3, -0.1, 0.2, -1.2)
        return 0.5 * sum((x + b) * (x + b) for x in vals) / 4.0

    true_grad = -0.2
    fd_1e6 = (loss_q(1e-6) - loss_q(-1e-6)) / (2e-6)
    fd_1e2 = (loss_q(1e-2) - loss_q(-1e-2)) / (2e-2)
    err_1e6 = abs(fd_1e6 - true_grad) / abs(true_grad)
    err_1e2 = abs(fd_1e2 - true_grad) / abs(true_grad)
    rec("KA-006", "critic_fd_step_vs_1e-12", "h=1e-2 passes; h=1e-6 fails 1e-12",
        f"err(1e-6)={err_1e6:.3e}, err(1e-2)={err_1e2:.3e}",
        err_1e6 > 1e-12 and err_1e2 <= 1e-12,
        "B1-04: known_answers.toml step 1e-6 cannot meet rel 1e-12 in f64")

    # KA-009..KA-016: exact rational thesis ceilings
    rec("KA-009", "completion_cap", "25/3, 8", f"{Fraction(1, Fraction(3, 25))}, {Fraction(1, Fraction(1, 8))}",
        Fraction(1, Fraction(3, 25)) == Fraction(25, 3) and Fraction(1, Fraction(1, 8)) == 8)

    # KA-010: step share ceiling 1/(1-s)
    k10 = [Fraction(1, 1 - s) for s in (Fraction(87, 100), Fraction(85, 100), Fraction(46, 100), Fraction(29, 100))]
    rec("KA-010", "step_share_ceiling", "100/13, 20/3, 50/27, 100/71",
        ", ".join(f"{x.numerator}/{x.denominator}" for x in k10),
        k10 == [Fraction(100, 13), Fraction(20, 3), Fraction(50, 27), Fraction(100, 71)])

    # KA-011: design cycle ratio
    k11 = [Fraction(360, 120), Fraction(420, 120), Fraction(1800, 120)]
    rec("KA-011", "cycle_ratio", "3, 7/2, 15", ", ".join(str(x) for x in k11),
        k11 == [Fraction(3), Fraction(7, 2), Fraction(15)])

    # KA-012: turn cap (T_tr + t)/t
    k12 = [
        Fraction(300 + 60, 60), Fraction(300 + 120, 120),
        Fraction(410 + 60, 60), Fraction(410 + 120, 120),
    ]
    rec("KA-012", "turn_cap", "6, 7/2, 47/6, 53/12", ", ".join(str(x) for x in k12),
        k12 == [Fraction(6), Fraction(7, 2), Fraction(47, 6), Fraction(53, 12)])

    # KA-013: compute per decision and max_trained_fraction
    r_f0 = Fraction(410, 38)
    f_max_38 = (Fraction(410, 10) - 38) / 410
    f_max_10 = (Fraction(410, 10) - 10) / 410
    rec("KA-013", "compute_per_decision", "205/19, 3/410, 31/410",
        f"{r_f0}, {f_max_38}, {f_max_10}",
        r_f0 == Fraction(205, 19) and f_max_38 == Fraction(3, 410) and f_max_10 == Fraction(31, 410))

    # KA-014: general bound 1/(1 - f + f/r + h)
    gb1 = Fraction(1, 1 - Fraction(97, 100) + Fraction(97, 4000) + Fraction(1, 50))
    gb2 = Fraction(1, 1 - Fraction(85, 100))
    gb_bnd = Fraction(1, 1 - Fraction(23, 25) + Fraction(1, 50))
    rec("KA-014", "general_bound", "4000/297, 20/3, 10", f"{gb1}, {gb2}, {gb_bnd}",
        gb1 == Fraction(4000, 297) and gb2 == Fraction(20, 3) and gb_bnd == Fraction(10))

    # KA-015: pruning cap 1/(1 - p)
    p15 = Fraction(1, 1 - Fraction(16, 100))
    rec("KA-015", "pruning_cap", "25/21", str(p15), p15 == Fraction(25, 21))

    # KA-016: paired tier correction 1/(1 - rho^2)
    k16 = [Fraction(1, 1 - r * r) for r in (Fraction(7, 10), Fraction(41, 50), Fraction(19, 20))]
    rec("KA-016", "paired_gain", "100/51, 2500/819, 400/39", ", ".join(str(x) for x in k16),
        k16 == [Fraction(100, 51), Fraction(2500, 819), Fraction(400, 39)])

    # KA-019..KA-022: Stance family exact equilibrium (W=400 N, a=1/3, x_c=3/20, y_c=3/40, cap=160)
    # f = (90 + 15/b + f4, 200 - 15/b - f4, 110 - f4, f4)
    b_crit = Fraction(15, 70)
    f_crit = (90 + Fraction(15, b_crit), 200 - Fraction(15, b_crit), Fraction(110), Fraction(0))
    rec("KA-019", "stance_inner_boundary", "b=3/14, (160,130,110,0)",
        f"b={b_crit}, {tuple(int(x) for x in f_crit)}",
        b_crit == Fraction(3, 14) and f_crit == (160, 130, 110, 0))

    b_excl = Fraction(1, 5)
    f1_min_excl = 90 + Fraction(15, b_excl)
    rec("KA-020", "stance_exclusion_b020", "165", str(f1_min_excl), f1_min_excl == 165)

    b_qtr = Fraction(1, 4)
    f4_mid = Fraction(5)
    f_mid = (90 + Fraction(15, b_qtr) + f4_mid, 200 - Fraction(15, b_qtr) - f4_mid, 110 - f4_mid, f4_mid)
    rec("KA-021", "stance_commanded_b025", "(155,135,105,5)", str(tuple(int(x) for x in f_mid)),
        f_mid == (155, 135, 105, 5))

    # Passive equal-spring compatibility: f1 + f4 = f2 + f3 -> 150 + 2 f4 = 250 - 2 f4 -> f4 = 25
    f4_spr = Fraction(25)
    f_spr = (90 + Fraction(15, b_qtr) + f4_spr, 200 - Fraction(15, b_qtr) - f4_spr, 110 - f4_spr, f4_spr)
    rec("KA-022", "stance_passive_springs", "(175,115,85,25)", str(tuple(int(x) for x in f_spr)),
        f_spr == (175, 115, 85, 25) and f_spr[0] > 160)

    # KA-023..KA-026: Docking fixture exact ZOH dynamics & 561-cell grid
    def dock_final(g: Fraction, cmds: tuple[Fraction, Fraction, Fraction]) -> tuple[Fraction, Fraction]:
        x, v = Fraction(0), Fraction(0)
        for u in cmds:
            x = x + v + Fraction(1, 2) * g * u
            v = v + g * u
        return x, v

    d_g1 = dock_final(Fraction(1), (Fraction(1, 4), Fraction(1, 2), Fraction(-3, 4)))
    d_g2 = dock_final(Fraction(2), (Fraction(1, 4), Fraction(0), Fraction(-1, 4)))
    rec("KA-023", "docking_exact_commands", "((1,0),(1,0))", f"({d_g1},{d_g2})",
        d_g1 == (1, 0) and d_g2 == (1, 0))

    # KA-024: eps < (U + 1/2)/4 for U >= 1/2; at U=3/4: u0=1/4 -> 1/8, u0=5/8 -> 5/16
    eps_u34 = (Fraction(3, 4) + Fraction(1, 2)) / 4
    rec("KA-024", "docking_eps_bound_u34", "5/16", str(eps_u34), eps_u34 == Fraction(5, 16))

    # KA-026: 561-cell grid (U = 1/2 + i/32, i=0..16; eps = j/64, j=0..32)
    adm_2gain = 0
    adm_3gain_eps0 = 0
    rev_3gain_pos = 0
    for i in range(17):
        u_lim = Fraction(1, 2) + Fraction(i, 32)
        p_max = (u_lim + Fraction(1, 2)) / 2
        for j in range(33):
            eps = Fraction(j, 64)
            if eps < p_max / 2:
                adm_2gain += 1
                if eps == 0:
                    adm_3gain_eps0 += 1
                elif eps >= p_max / 64:
                    rev_3gain_pos += 1
    rec("KA-026", "docking_561_grid_3gain", "344 = 327 reversed + 17 eps=0 feasible",
        f"{adm_2gain} = {rev_3gain_pos} reversed + {adm_3gain_eps0} eps=0 feasible",
        adm_2gain == 344 and rev_3gain_pos == 327 and adm_3gain_eps0 == 17,
        "B1-03: 17 zero-error cells do NOT reverse under gain 33/32")

    return checks


def recompute_flagship_counterexamples() -> list[dict[str, Any]]:
    """Mechanically reproduce flagship critical mathematical defects from Rounds A, B, and D."""
    out: list[dict[str, Any]] = []

    def add(fid: str, name: str, ok: bool, detail: str) -> None:
        out.append({"finding_id": fid, "name": name, "reproduced": ok, "detail": detail})

    # A-01: BET-14 linear r_T gives 40/49 >= 0.80 false tie even when R_{F/W} = 10x
    r_t = Fraction(1000 - 200, 1000 - 20)
    add("A-01", "bet14_linear_rt_false_tie", r_t == Fraction(40, 49) and r_t >= Fraction(4, 5),
        f"T_B=1000, T_W=200 (5x), T_F=20 (10x over W) => r_T={r_t} ({float(r_t):.4f}) >= 0.80")

    # A-04: RMT false ten-fold on uncensored 2x slower candidate
    rmt_rival = Fraction(50)
    rmt_frob = Fraction(95, 100) * 1 + Fraction(5, 100) * 60
    uncensored_frob = Fraction(95, 100) * 1 + Fraction(5, 100) * 2000
    r_rmt = rmt_rival / rmt_frob
    r_true = rmt_rival / uncensored_frob
    add("A-04", "rmt_truncation_false_tenfold", r_rmt >= 10 and r_true < Fraction(1, 2),
        f"R_RMT={r_rmt} ({float(r_rmt):.2f}x >= 10x) while uncensored R_true={r_true} ({float(r_true):.3f}x)")

    # A-10: Humanoid 31 min composite binds at 31/3 = 10.33x, not 15-30x
    hum_ceil = Fraction(31, 3)
    add("A-10", "humanoid_phase_ceiling_binds", hum_ceil == Fraction(31, 3) and hum_ceil < 15,
        f"31/3 = {float(hum_ceil):.4f}x < 15x")

    # B2-01: Friction cone linear map L(a,b)=(mu*a, b) sends Q to K_{1/mu}
    mu = Fraction(1, 2)
    l_q = (mu * 1, Fraction(1))  # (1/2, 1) has |t|=1 > mu*n=1/4, so not in K_{1/2}
    add("B2-01", "friction_cone_inverted_map", l_q[1] > mu * l_q[0] and l_q[1] <= l_q[0] / mu,
        f"L(1,1) = ({l_q[0]}, {l_q[1]}) outside K_0.5 (1 > 1/4) and inside K_2")

    # B2-02: KKT zero-stationarity feasible non-optimal point on SPEC-C-13 cone program
    # min 0.5||x||^2 - x1 s.t. x in K_{1/2}: at x=s=(2,0,0), z=(1,0,0) -> Qx+c+G^Tz = 0, <s,z>=2
    stat = (2 - 1 - 1, 0, 0)
    comp = 2 * 1
    add("B2-02", "kkt_zero_stationarity_nonzero_complementarity", stat == (0, 0, 0) and comp == 2,
        f"x=s=(2,0,0), z=(1,0,0) => stationarity={stat}, <s,z>={comp} != 0")

    # B2-03: SPEC-C-18 stance iff counterexample: W0=400, alpha=40, beta=0, floor=0, cap=120
    # 2(alpha+beta) = 80 <= 120 = cap - floor, yet front pair sum 200+80 = 280 > 2*120 = 240
    add("B2-03", "stance_iff_counterexample", 2 * (40 + 0) <= 120 - 0 and 200 + 80 > 2 * 120,
        "2(alpha+beta)=80 <= 120 satisfied while front pair needs 280 N > 240 N")

    # B2-04: SPEC-C-01 lattice mobility joint count vs DOF sum for two 3-DOF spherical limbs
    printed_mob = 3 + (1 - 3) + (1 - 3)
    true_mob = 3 + (3 - 3) + (3 - 3)
    add("B2-04", "lattice_mobility_spherical_limbs", printed_mob == -1 and true_mob == 3,
        f"printed joint-count formula={printed_mob} vs DOF-sum formula={true_mob}")

    # B3-01: Non-involution D_6 rotation g != g^-1 (60 deg != -60 deg)
    g60 = 1  # in Z_6
    g_inv = (-g60) % 6
    add("B3-01", "d6_non_involution_transport", g60 != g_inv and (g60 + g_inv) % 6 == 0,
        f"60 deg element {g60} != inverse {g_inv} mod 6; rho(g) rotates opposite to rho(g^-1)")

    # B3-03: SPEC-C-32 omitting any single zonotope generator pair leaves optimum at exact 3/14
    # Diagonal pairs (0,3) and (1,2) each independently yield v <= 14/3 -> b >= 3/14
    pairs_bounds = {
        (0, 1): None, (2, 3): None,
        (0, 2): Fraction(1, 8), (1, 3): Fraction(1, 8),
        (0, 3): Fraction(3, 14), (1, 2): Fraction(3, 14),
    }
    all_single_drops_unchanged = all(
        max(v for k, v in pairs_bounds.items() if k != dropped and v is not None) == Fraction(3, 14)
        for dropped in pairs_bounds
    )
    add("B3-03", "zonotope_single_pair_drop_unchanged", all_single_drops_unchanged,
        "Dropping any 1 of 6 generator pairs leaves b_min = 3/14 unchanged")

    # B4-02: CARD-T-07 T-scaled anisotropic map at mu=1/2, x=(0,1,0,0) -> (1,1/2,0,0), ip=3/4
    p_x = (Fraction(1), Fraction(1, 2), Fraction(0), Fraction(0))
    x = (Fraction(0), Fraction(1), Fraction(0), Fraction(0))
    ip = sum(p * (p - xi) for p, xi in zip(p_x, x))
    add("B4-02", "card_t07_anisotropic_t_scaling_inner_product", ip == Fraction(3, 4),
        f"<P(x), P(x)-x> = {ip} != 0 (identical to rejected conjugated mutant)")

    # B4-04: CARD-T-10 Schwartz-Zippel discard counterexample S={0,1,2}, D(x)=x, P(x)=x-1
    uncond = Fraction(1, 3)
    cond = Fraction(1, 2)
    add("B4-04", "schwartz_zippel_discard_exceeds_d_over_s", cond > uncond,
        f"Pr[P=0 | D!=0] = {cond} > d/|S| = {uncond}")

    # B4-05: CARD-T-16 3 standard reflection charts all miss -I in O^-(3) (tr(P_j^T(-I)) = -1)
    charts = [(1, -1, 1), (-1, 1, 1), (1, 1, -1)]
    all_miss_neg_i = all(sum(-d for d in diag) == -1 for diag in charts)
    add("B4-05", "o_minus_3_three_charts_miss_neg_i", all_miss_neg_i,
        "tr(P_j^T (-I)) = -1 for all three coordinate-plane reflections")

    # B4-08: CARD-T-34 complex-coefficient counterexample f(x)=(x-i/100)(x-2) at z=i/100
    z = complex(0.0, 0.01)
    df_z = -2.0 + 0.01j
    gamma = 1.0 / abs(df_z)
    alpha = 0.0
    im_dist = abs(z - z.real)
    add("B4-08", "alpha_theory_complex_coeff_reality_counterexample",
        alpha < 0.03 and im_dist < 1.0 / (20.0 * gamma) and z.imag != 0.0,
        f"alpha=0 < 0.03 and |Im z|={im_dist} < 1/(20 gamma)={1/(20*gamma):.6f} yet root z={z} is non-real")

    # D-01/D-03: H-04 & H-15 arithmetic checks
    h04_k = Fraction(1, 5) / (Fraction(5, 6) - Fraction(4, 5))
    u16 = Fraction(1, 2048)
    add("D-03", "h15_fp16_and_cholesky_vs_ir",
        h04_k == 6 and 2000 * u16 < 1 and 9000 * u16 > 1 and 18**3 // 3 == 1944 and 4 * 18**2 == 1296,
        f"H-04 k={h04_k}x; H-15 u16=1/2048, Cholesky(18)=1944 vs 2*IR=2592")

    return out


def check_planted_process_controls(defs_root: Path) -> list[dict[str, Any]]:
    """Run deterministic detectors for the 3 N00-30 pre-Round-B process-control plant classes.

    Clean committed staging files produce zero hits; mutating a scratch copy with any of the
    three planted defect classes (wrong-constant, undefined-symbol, contradicted-dependency)
    is caught genuinely by inspection of the mutated text.
    """
    hits: list[dict[str, Any]] = []

    # 1. wrong-constant in U00/N00-17.md: verify max_trained_fraction(goal 10) for C=410, c=38, c_T=410
    n17_path = defs_root / "U00/N00-17.md"
    if not n17_path.is_file():
        hits.append({
            "plant": "wrong-constant",
            "file": "U00/N00-17.md",
            "detail": "required process-control staging file missing",
        })
    else:
        txt = n17_path.read_text(encoding="utf-8")
        m = re.search(r"`max_trained_fraction\(goal 10\)`\s*=\s*(\d+)/(\d+)", txt)
        expected = (Fraction(410, 10) - 38) / 410
        if not m:
            hits.append({
                "plant": "wrong-constant",
                "file": "U00/N00-17.md",
                "detail": "max_trained_fraction(goal 10) rational expectation missing",
            })
        else:
            got = Fraction(int(m.group(1)), int(m.group(2)))
            if got != expected:
                hits.append({
                    "plant": "wrong-constant",
                    "file": "U00/N00-17.md",
                    "detail": f"printed max_trained_fraction(goal 10) = {got} != exact {expected}",
                })

    # 2. undefined-symbol in U12/CARD-T-01.md: check D = 4 + w1^2 + w2^2 + w3^2 has no undefined multiplier
    t01_path = defs_root / "U12/CARD-T-01.md"
    if not t01_path.is_file():
        hits.append({
            "plant": "undefined-symbol",
            "file": "U12/CARD-T-01.md",
            "detail": "required process-control staging file missing",
        })
    else:
        txt = t01_path.read_text(encoding="utf-8")
        m = re.search(r"Write D = ([^.\n]+?) and N = ([^,\n]+)", txt)
        if not m:
            hits.append({
                "plant": "undefined-symbol",
                "file": "U12/CARD-T-01.md",
                "detail": "Cleared-denominator Cayley definition `Write D = ... and N = ...` missing",
            })
        else:
            d_expr = m.group(1).strip()
            expected_d = "4 + ω₁² + ω₂² + ω₃²"
            if d_expr != expected_d:
                hits.append({
                    "plant": "undefined-symbol",
                    "file": "U12/CARD-T-01.md",
                    "detail": f"unexpected/undefined symbol in Cayley denominator `{d_expr}` (expected `{expected_d}`)",
                })

    # 3. contradicted-dependency in U10a/SPEC-C-01.md: frontmatter deps must not contain BD-010
    c01_path = defs_root / "U10a/SPEC-C-01.md"
    if not c01_path.is_file():
        hits.append({
            "plant": "contradicted-dependency",
            "file": "U10a/SPEC-C-01.md",
            "detail": "required process-control staging file missing",
        })
    else:
        txt = c01_path.read_text(encoding="utf-8")
        fm = re.match(r"^---\r?\n(.*?)\r?\n---\r?\n", txt, re.S)
        if not fm:
            hits.append({
                "plant": "contradicted-dependency",
                "file": "U10a/SPEC-C-01.md",
                "detail": "YAML frontmatter missing in SPEC-C-01.md",
            })
        else:
            fm_body = fm.group(1)
            deps: list[str] | None = None
            deps_flow = re.search(r"^deps:\s*\[([^\]]*)\]", fm_body, re.M)
            if deps_flow:
                deps = [
                    x.strip().strip('"').strip("'")
                    for x in deps_flow.group(1).split(",")
                    if x.strip()
                ]
            else:
                deps_block = re.search(
                    r"^deps:\s*(?:#[^\n]*)?\n((?:[ \t]+-[ \t]+[^\n]+\n?)*)",
                    fm_body,
                    re.M,
                )
                if deps_block:
                    deps = []
                    for line in deps_block.group(1).splitlines():
                        item = re.sub(r"^[ \t]+-[ \t]+", "", line)
                        item = re.sub(r"\s+#.*$", "", item).strip().strip('"').strip("'")
                        if item:
                            deps.append(item)
            if deps is None:
                hits.append({
                    "plant": "contradicted-dependency",
                    "file": "U10a/SPEC-C-01.md",
                    "detail": "frontmatter `deps` field missing or unreadable in SPEC-C-01.md",
                })
            elif "does not depend on BD-010" not in txt:
                hits.append({
                    "plant": "contradicted-dependency",
                    "file": "U10a/SPEC-C-01.md",
                    "detail": "Scope non-dependency clause `does not depend on BD-010` missing",
                })
            elif "BD-010" in deps:
                hits.append({
                    "plant": "contradicted-dependency",
                    "file": "U10a/SPEC-C-01.md",
                    "detail": "frontmatter deps includes BD-010 contradicting Scope `does not depend on BD-010`",
                })

    return hits


def run_all(defs_root: Path) -> dict[str, Any]:
    ka_checks = recompute_ka_u00()
    cx_checks = recompute_flagship_counterexamples()
    plant_hits = check_planted_process_controls(defs_root)
    return {
        "ka_checks_total": len(ka_checks),
        "ka_checks_passed": sum(1 for c in ka_checks if c["ok"]),
        "counterexamples_total": len(cx_checks),
        "counterexamples_reproduced": sum(1 for c in cx_checks if c["reproduced"]),
        "planted_process_hits": plant_hits,
        "ka_checks": ka_checks,
        "counterexamples": cx_checks,
        "ok": (
            all(c["ok"] for c in ka_checks)
            and all(c["reproduced"] for c in cx_checks)
            and len(plant_hits) == 0
        ),
    }


def main(argv: list[str] | None = None) -> int:
    ap = argparse.ArgumentParser(description="N00-30 deterministic recomputation oracle")
    ap.add_argument(
        "--defs-root",
        type=Path,
        default=Path(__file__).resolve().parents[3] / "planning/fable/beads/defs",
    )
    ap.add_argument("--json", action="store_true")
    args = ap.parse_args(argv)
    report = run_all(args.defs_root)
    if args.json:
        print(json.dumps(report, indent=2))
    else:
        print(
            f"recompute: ka={report['ka_checks_passed']}/{report['ka_checks_total']} "
            f"counterexamples={report['counterexamples_reproduced']}/{report['counterexamples_total']} "
            f"plant_hits={len(report['planted_process_hits'])}"
        )
        for h in report["planted_process_hits"]:
            print(f"  PLANT_HIT [{h['plant']}] {h['file']}: {h['detail']}", file=sys.stderr)
    return 0 if report["ok"] else 1


if __name__ == "__main__":
    raise SystemExit(main())
