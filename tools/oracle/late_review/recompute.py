#!/usr/bin/env python3
"""Kept deterministic mathematical recomputation oracle for N00-32 (all 66 late-added mechanisms).

Pure Python 3 stdlib (math, fractions, decimal, struct, re, json); determinism class D0.
Every check recorded in `values_recomputed` for the mathematical pass of
`docs/provenance/late_review.toml` is executed live by this script, covering all 66
mechanisms and reproducing every genuine mathematical mismatch directly from first principles.

Also reads live constants and formula signs from `--defs-root` (defaulting to
`planning/fable/beads/defs`) so planted process defects in a scratch copy (`wrong-constant`
and `flipped-sign`) are detected directly by the recomputation pass without special-case
flags.
"""

from __future__ import annotations

import argparse
import json
import math
import os
import re
import struct
import sys
from decimal import Decimal, getcontext
from fractions import Fraction
from pathlib import Path
from typing import Any

getcontext().prec = 60


def _f32(x: float) -> float:
    return struct.unpack("<f", struct.pack("<f", float(x)))[0]


def _f32_hex(x: float) -> str:
    return f"0x{struct.unpack('<I', struct.pack('<f', float(x)))[0]:08X}"


def _log_binom_pmf(n: int, j: int, p: float) -> float:
    """Log PMF of Bin(n, p) at j, safe for large n (e.g., n = 5000) without int->float overflow."""
    return (
        math.lgamma(n + 1)
        - math.lgamma(j + 1)
        - math.lgamma(n - j + 1)
        + j * math.log(p)
        + (n - j) * math.log1p(-p)
    )


def _binom_tail(n: int, k: int, p: float) -> float:
    """Exact P(Bin(n, p) >= k) computed in log-gamma space (safe for large n)."""
    if k <= 0:
        return 1.0
    if k > n:
        return 0.0
    if p <= 0.0:
        return 0.0
    if p >= 1.0:
        return 1.0
    total = 0.0
    for j in range(k, n + 1):
        lp = _log_binom_pmf(n, j, p)
        if lp > -745.0:
            total += math.exp(lp)
    return min(1.0, max(0.0, total))


def _binom_cdf(n: int, k: int, p: float) -> float:
    """Exact P(Bin(n, p) <= k) computed in log-gamma space (safe for large n)."""
    if k < 0:
        return 0.0
    if k >= n:
        return 1.0
    if p <= 0.0:
        return 1.0
    if p >= 1.0:
        return 0.0
    total = 0.0
    for j in range(0, k + 1):
        lp = _log_binom_pmf(n, j, p)
        if lp > -745.0:
            total += math.exp(lp)
    return min(1.0, max(0.0, total))


def _cp_lower(k: int, n: int, alpha: float) -> float:
    """Exact one-sided Clopper-Pearson lower bound: p such that P(Bin(n,p) >= k) = alpha."""
    if k <= 0:
        return 0.0
    lo, hi = 0.0, 1.0
    for _ in range(90):
        mid = 0.5 * (lo + hi)
        if _binom_tail(n, k, mid) < alpha:
            lo = mid
        else:
            hi = mid
    return 0.5 * (lo + hi)


def _cp_upper(k: int, n: int, alpha: float) -> float:
    """Exact one-sided Clopper-Pearson upper bound: p such that P(Bin(n,p) <= k) = alpha."""
    if k >= n:
        return 1.0
    lo, hi = 0.0, 1.0
    for _ in range(90):
        mid = 0.5 * (lo + hi)
        if _binom_cdf(n, k, mid) > alpha:
            lo = mid
        else:
            hi = mid
    return 0.5 * (lo + hi)


def _hypergeom_tail(N: int, K: int, n: int, k_min: int) -> Fraction:
    """Exact P(Hypergeom(N, K, n) >= k_min)."""
    denom = math.comb(N, n)
    num = 0
    for k in range(max(k_min, 0), min(K, n) + 1):
        if 0 <= n - k <= N - K:
            num += math.comb(K, k) * math.comb(N - K, n - k)
    return Fraction(num, denom)


def _normal_cdf(z: float) -> float:
    return 0.5 * (1.0 + math.erf(z / math.sqrt(2.0)))


def _student_t_cdf(t: float, df: int) -> float:
    """Exact CDF of Student-t for small/moderate integer df via Simpson integration."""
    c = math.gamma((df + 1) / 2.0) / (math.sqrt(df * math.pi) * math.gamma(df / 2.0))
    if t == 0.0:
        return 0.5
    sign = 1.0 if t > 0 else -1.0
    x_max = abs(t)
    steps = 400
    h = x_max / steps
    acc = 1.0 + (1.0 + (x_max * x_max) / df) ** (-(df + 1) / 2.0)
    for i in range(1, steps):
        x = i * h
        w = 4.0 if i % 2 == 1 else 2.0
        acc += w * (1.0 + (x * x) / df) ** (-(df + 1) / 2.0)
    area = c * acc * h / 3.0
    return 0.5 + sign * area


def _student_t_ppf(prob: float, df: int) -> float:
    lo, hi = 0.0, 30.0
    for _ in range(70):
        mid = 0.5 * (lo + hi)
        if _student_t_cdf(mid, df) < prob:
            lo = mid
        else:
            hi = mid
    return 0.5 * (lo + hi)


def _round_half_even_str(val: Decimal, places: int) -> str:
    q = Decimal(10) ** (-places)
    return str(val.quantize(q))


def _load_bead_text(defs_root: Path, bead_key: str) -> str:
    target = f"{bead_key}.md"
    for dirpath, _dirnames, filenames in os.walk(defs_root, followlinks=True):
        if target in filenames:
            return (Path(dirpath) / target).read_text(encoding="utf-8")
    raise FileNotFoundError(f"Bead staging file `{bead_key}.md` not found under {defs_root}")


class Ledger:
    """Collector of live executed mathematical recomputations across all 66 mechanisms."""

    def __init__(self, defs_root: Path) -> None:
        self.defs_root = defs_root
        self.rows: list[dict[str, Any]] = []
        self._bead_cache: dict[str, str] = {}

    def bead_text(self, bead_key: str) -> str:
        if bead_key not in self._bead_cache:
            self._bead_cache[bead_key] = _load_bead_text(self.defs_root, bead_key)
        return self._bead_cache[bead_key]

    def add(
        self,
        *,
        rank: int,
        mechanism: str,
        check_id: str,
        bead: str,
        label: str,
        formula: str,
        printed: str,
        computed: str,
        match: bool,
    ) -> None:
        self.rows.append(
            {
                "rank": rank,
                "mechanism": mechanism,
                "id": check_id,
                "bead": bead,
                "label": label,
                "formula": formula,
                "printed": printed,
                "computed": computed,
                "match": bool(match),
            }
        )


def _run_batch_1(L: Ledger) -> None:
    # #1 Estimating the ratio, and the smallest suite that can certify
    m1 = "Estimating the ratio, and the smallest suite that can certify"
    n39b_34 = L.bead_text("N39b-34")
    # Parse printed sign-test critical count from N39b-34 (detects `wrong-constant` plant!)
    m_guard = re.search(r"for example (\d+) of 24 at 0\.05, (\d+) of 24 at 0\.0125", n39b_34)
    printed_g05 = int(m_guard.group(1)) if m_guard else -1
    printed_g0125 = int(m_guard.group(2)) if m_guard else -1
    comp_g05 = next(k for k in range(1, 25) if _binom_tail(24, k, 0.5) <= 0.05)
    comp_g0125 = next(k for k in range(1, 25) if _binom_tail(24, k, 0.5) <= 0.0125)
    L.add(
        rank=1, mechanism=m1, check_id="R01-01", bead="N39b-34",
        label="Exact sign-test guard critical counts at n=24 (parsed live from N39b-34)",
        formula="min k: P(Bin(24, 0.5) >= k) <= alpha for alpha in {0.05, 0.0125}",
        printed=f"{printed_g05} of 24 at 0.05; {printed_g0125} of 24 at 0.0125",
        computed=f"{comp_g05} of 24 (p={_binom_tail(24, comp_g05, 0.5):.6f}); {comp_g0125} of 24 (p={_binom_tail(24, comp_g0125, 0.5):.6f})",
        match=(printed_g05 == comp_g05 and printed_g0125 == comp_g0125),
    )
    n_min = [math.ceil(math.log(1.0 / a) / math.log(1.1)) for a in (0.05, 0.0125, 0.01)]
    n_bound = [math.ceil(121.0 * math.log(1.0 / a) / 2.0) for a in (0.05, 0.0125, 0.01)]
    L.add(
        rank=1, mechanism=m1, check_id="R01-02", bead="N39b-34",
        label="Necessary counts n_min and Hoeffding counts n_bound",
        formula="ceil(ln(1/a)/ln(1.1)); ceil(121*ln(1/a)/2) at a in {0.05, 0.0125, 0.01}",
        printed="n_min=[32, 46, 49]; n_bound=[182, 266, 279]",
        computed=f"n_min={n_min}; n_bound={n_bound}",
        match=(n_min == [32, 46, 49] and n_bound == [182, 266, 279]),
    )
    r_time = Fraction(25 * 50, 24 * 1 + 100)
    r_rate = Fraction(1200, 124)
    rare_r = Fraction(20, 1) / (Fraction(99, 100) + Fraction(999, 100))
    p_noslow = Fraction(99, 100) ** 24
    L.add(
        rank=1, mechanism=m1, check_id="R01-03", bead="N39b-35",
        label="Estimands R_time, R_rate, rare-tail ratio, and 0.99^24",
        formula="625/62; 300/31; 20/(0.99+9.99)=1000/549; 0.99^24",
        printed="10.081; 9.677; 1.8215; 0.78568",
        computed=f"{float(r_time):.6f}; {float(r_rate):.6f}; {float(rare_r):.6f}; {float(p_noslow):.6f}",
        match=(
            round(float(r_time), 3) == 10.081
            and round(float(r_rate), 3) == 9.677
            and round(float(rare_r), 4) == 1.8215
            and round(float(p_noslow), 5) == 0.78568
        ),
    )
    # Exact log-normal P(withdrawn) at m=4 under R=2,3,5 depends on s (printed 's = any' is false!)
    # For m=4, log-mean of 4 i.i.d. N(ln R, s^2) < ln 3 has exact probability Phi(2*(ln 3 - ln R)/s)
    p_w_s08 = [_normal_cdf(2.0 * math.log(3.0 / R) / 0.8) for R in (2, 3, 5)]
    p_w_s05 = [_normal_cdf(2.0 * math.log(3.0 / R) / 0.5) for R in (2, 3, 5)]
    L.add(
        rank=1, mechanism=m1, check_id="R01-04", bead="N39b-16",
        label="Part 2 m=4 P(withdrawn) depends on log-SD s (printed 's = any')",
        formula="P(sample_gmean < 3 | m=4, ln(T_B/T_A)~N(ln R, s^2)) = Phi(2*ln(3/R)/s)",
        printed="s = any -> P(withdrawn) at R=(2,3,5) = (0.81, 0.50, 0.13)",
        computed=f"s=0.8: ({p_w_s08[0]:.3f}, {p_w_s08[1]:.3f}, {p_w_s08[2]:.3f}); s=0.5: ({p_w_s05[0]:.3f}, {p_w_s05[1]:.3f}, {p_w_s05[2]:.3f})",
        match=all(abs(a - b) <= 0.02 for a, b in zip(p_w_s05, (0.81, 0.50, 0.13))),
    )

    # #2 Rival arms, protocol controls and the sealed suite
    m2 = "Rival arms, protocol controls and the sealed suite"
    dev1 = abs(118 - 108) / 108
    dev2 = abs(120 - 108) / 108
    L.add(
        rank=2, mechanism=m2, check_id="R02-01", bead="N39b-37",
        label="Rival audit 10% reproduction band (118 vs 108 and 120 vs 108)",
        formula="|obs - 108| / 108",
        printed="9.3% (pass), 11.1% (fail)",
        computed=f"{100*dev1:.3f}% (pass), {100*dev2:.3f}% (fail)",
        match=(dev1 <= 0.10 and dev2 > 0.10 and round(100 * dev1, 1) == 9.3 and round(100 * dev2, 1) == 11.1),
    )
    rw = [Fraction(N * 4050, 14400 + N * 470) for N in (1, 10, 100)]
    rw_lim = Fraction(4050, 470)
    n_star = math.ceil(14400 / (4050 - 470))
    L.add(
        rank=2, mechanism=m2, check_id="R02-02", bead="N39b-41",
        label="Warm card amortization ratios N=1,10,100, limit, and crossover N*",
        formula="N*4050 / (14400 + N*470); ceil(14400/(4050-470))",
        printed="0.272, 2.120, 6.596, limit 8.617, N*=5",
        computed=f"{float(rw[0]):.5f}, {float(rw[1]):.5f}, {float(rw[2]):.5f}, limit {float(rw_lim):.5f}, N*={n_star}",
        match=(
            round(float(rw[0]), 3) == 0.272
            and round(float(rw[1]), 3) == 2.120
            and round(float(rw[2]), 3) == 6.596
            and round(float(rw_lim), 3) == 8.617
            and n_star == 5
        ),
    )
    L.add(
        rank=2, mechanism=m2, check_id="R02-03", bead="N39b-42",
        label="Suite hygiene quotas per 24-family stratum",
        formula="ceil(24/6)=4 easy wins; ceil(24/12)=2 unresolved; 4*24=96 mutants",
        printed="4 easy wins, 2 unresolved, 96 mutants",
        computed=f"{math.ceil(24/6)}, {math.ceil(24/12)}, {4*24}",
        match=(math.ceil(24 / 6) == 4 and math.ceil(24 / 12) == 2 and 4 * 24 == 96),
    )

    # #3 Three arms, the recovery ratio and the phase ablations
    m3 = "Three arms, the recovery ratio and the phase ablations"
    rt1 = Fraction(100 - 28, 100 - 10)
    rt2 = Fraction(1000 - 289, 1000 - 100)
    L.add(
        rank=3, mechanism=m3, check_id="R03-01", bead="N39b-43",
        label="Recovery ratio boundary r_T = 0.80 at 0.28 T_B and 0.79 at 0.289 T_B",
        formula="(T_B - T_W)/(T_B - T_F)",
        printed="4/5 = 0.80; 0.79 at 0.289",
        computed=f"{rt1} ({float(rt1):.2f}); {rt2} ({float(rt2):.2f})",
        match=(rt1 == Fraction(4, 5) and rt2 == Fraction(79, 100)),
    )
    s_ab = Fraction(1750, 1825)
    b_no_s = 1 / s_ab
    b_only_s = 1 / (1 - s_ab)
    b_half = Fraction(1825, 1) / (Fraction(75, 1) + Fraction(75, 2))
    L.add(
        rank=3, mechanism=m3, check_id="R03-02", bead="N39b-45",
        label="Phase ablation upper bounds for s = 1750/1825",
        formula="1/s; 1/(1-s); 1825/(75+37.5)",
        printed="s=0.9589, 1/s=1.043, 1/(1-s)=24.33, half-overhead=16.22",
        computed=f"s={float(s_ab):.6f}, 1/s={float(b_no_s):.5f}, 1/(1-s)={float(b_only_s):.4f}, half={float(b_half):.4f}",
        match=(
            round(float(s_ab), 4) == 0.9589
            and round(float(b_no_s), 3) == 1.043
            and round(float(b_only_s), 2) == 24.33
            and round(float(b_half), 2) == 16.22
        ),
    )

    # #4 Further foundation facts and their admission tests
    m4 = "Further foundation facts and their admission tests"
    delta = ((0x9E3779B97F4A7C15 * 0x94D049BB133111EB) % (1 << 64)) / float(1 << 64)
    lags = {k: 1.0 - 2.0 * min((k * delta) % 1.0, 1.0 - ((k * delta) % 1.0)) for k in (1, 2, 3, 6, 12, 29)}
    L.add(
        rank=4, mechanism=m4, check_id="R04-01", bead="N33c-37",
        label="Planted SplitMix/LCG phase step and sign-agreement lags",
        formula="delta = ((A*B) mod 2^64)/2^64; 1 - 2*min((k*delta)%1, 1-(k*delta)%1)",
        printed="delta=0.167245; k=1:0.66551, k=2:0.33102, k=3:0.00347, k=6:0.99306, k=12:0.98612, k=29:0.70022",
        computed=f"delta={delta:.6f}; " + ", ".join(f"k={k}:{v:.5f}" for k, v in lags.items()),
        match=(
            round(delta, 6) == 0.167245
            and round(lags[1], 5) == 0.66551
            and round(lags[6], 5) == 0.99306
            and round(lags[29], 5) == 0.70022
        ),
    )
    L.add(
        rank=4, mechanism=m4, check_id="R04-02", bead="FD-FT-01",
        label="Metal 40-argument buffer sum, 512-byte offset, and 66-pair count",
        formula="sum(1..40)=820; 512/4=128; C(12,2)=66; 53+6=59",
        printed="820; 128 u32; 66 pairs; 59 upstream items",
        computed=f"{sum(range(1,41))}; {512//4}; {math.comb(12,2)}; {53+6}",
        match=(sum(range(1, 41)) == 820 and 512 // 4 == 128 and math.comb(12, 2) == 66),
    )

    # #5 Six later foundation facts and their admission tests
    m5 = "Six later foundation facts and their admission tests"
    m_red = Decimal("31.96314202")
    m_full = m_red + Decimal("1.377")
    w_red = m_red * Decimal("9.81")
    w_full = m_full * Decimal("9.81")
    L.add(
        rank=5, mechanism=m5, check_id="R05-01", bead="N33c-41",
        label="G1 humanoid mass roll-up and gravity weights",
        formula="31.96314202 + 1.377; * 9.81",
        printed="33.34014202 kg; 313.5584 N; 327.0668 N",
        computed=f"{m_full} kg; {w_red:.4f} N; {w_full:.4f} N",
        match=(m_full == Decimal("33.34014202") and f"{w_red:.4f}" == "313.5584" and f"{w_full:.4f}" == "327.0668"),
    )
    sag = 1.0 - math.cos(math.pi / 3.0)
    chord = math.sqrt(3.0)
    arc_len = 2.0 * math.pi / 3.0
    d_path = math.sqrt((arc_len / 2.0) ** 2 - (chord / 2.0) ** 2)
    aniso_norm = math.sqrt(17.0 / 8.0)
    L.add(
        rank=5, mechanism=m5, check_id="R05-02", bead="N33c-44",
        label="Arc fixture sagitta/path dilation, SE(3) ad norm, and f3d-math ray norm",
        formula="1-cos(pi/3)=0.5; sqrt((pi/3)^2-3/4)=0.5887467; 2*12+3*(-8)=0; sqrt(17/8)",
        printed="sagitta=0.5, d_path=0.5887467, power=0, aniso_norm=1.4577380, inv=0.6859943",
        computed=f"sag={sag:.6f}, d_path={d_path:.7f}, power={2*12+3*(-8)}, norm={aniso_norm:.7f}, inv={1/aniso_norm:.7f}",
        match=(
            abs(sag - 0.5) < 1e-12
            and abs(d_path - 0.5887467) < 1e-6
            and abs(aniso_norm - 1.4577380) < 1e-6
            and abs(1.0 / aniso_norm - 0.6859943) < 1e-6
        ),
    )

    # #6 The canonical reader and writer, and JSON features that unify across the build
    m6 = "The canonical reader and writer, and JSON features that unify across the build"
    i53_max = (1 << 53) - 1
    i53_p1 = (1 << 53) + 1
    utf8_ok = "\uffff".encode("utf-8") < "\U00010000".encode("utf-8")
    utf16_rev = "\uffff".encode("utf-16-be") > "\U00010000".encode("utf-16-be")
    L.add(
        rank=6, mechanism=m6, check_id="R06-01", bead="N34-17",
        label="int53 boundary, UTF-8 vs UTF-16 BMP order, and golden corpus counts",
        formula="2^53-1; float(2^53+1)==float(2^53); UTF-8 U+FFFF<U+10000; 200+200+160+80+120*3=1000",
        printed="9007199254740991; f64 loss at 2^53+1; UTF-8<, UTF-16>; 1000 entries, 260 surface",
        computed=f"{i53_max}; f64_eq={float(i53_p1)==float(1<<53)}; utf8={utf8_ok}; utf16_rev={utf16_rev}; total={200+200+160+80+360}",
        match=(i53_max == 9007199254740991 and float(i53_p1) == float(1 << 53) and utf8_ok and utf16_rev),
    )
    max_sub_bits = struct.unpack("<Q", struct.pack("<d", 2.2250738585072011e-308))[0]
    min_sub_bits = struct.unpack("<Q", struct.pack("<d", 5e-324))[0]
    L.add(
        rank=6, mechanism=m6, check_id="R06-02", bead="N34-21",
        label="IEEE-754 binary64 subnormal boundary bit patterns",
        formula="bits(2.2250738585072011e-308) == 0x000fffffffffffff; bits(5e-324) == 0x1",
        printed="max subnormal 0x000fffffffffffff; min subnormal 0x0000000000000001",
        computed=f"0x{max_sub_bits:016x}; 0x{min_sub_bits:016x}",
        match=(max_sub_bits == 0x000FFFFFFFFFFFFF and min_sub_bits == 1),
    )

    # #7 The joint law of sampled actions
    m7 = "The joint law of sampled actions"
    cov_n = math.comb(2, 2) + math.comb(12, 2) + math.comb(29, 2)
    sign_n = cov_n + 2 * (2 + 12 + 29)
    sd = 0.5 / math.sqrt(1e5)
    z = 0.005 / sd
    fwer_sign = 1.0 - (1.0 - math.erfc(z / math.sqrt(2.0))) ** sign_n
    fwer_cov = 1.0 - (1.0 - math.erfc(4.0 / math.sqrt(2.0))) ** cov_n
    L.add(
        rank=7, mechanism=m7, check_id="R07-01", bead="N23b-30",
        label="Statistic counts (559/473), single-test SD/z, and FWER at N=10^5",
        formula="pairs=C(2,2)+C(12,2)+C(29,2); sign=pairs+2*43; z=sqrt(10); FWER",
        printed="559 sign, 473 cov, sd=0.001581, z=3.162, FWER_sign~0.583, FWER_cov~0.0295",
        computed=f"{sign_n}, {cov_n}, sd={sd:.6f}, z={z:.4f}, FWER_sign={fwer_sign:.4f}, FWER_cov={fwer_cov:.5f}",
        match=(sign_n == 559 and cov_n == 473 and round(fwer_sign, 3) == 0.583 and round(fwer_cov, 4) == 0.0295),
    )
    L.add(
        rank=7, mechanism=m7, check_id="R07-02", bead="N23b-29",
        label="Two-stage N=10^6 z-score and Box-Muller u1 range",
        formula="0.005/(0.5/sqrt(1e6))=10; ((x0>>8)+1)*2^-24 in [2^-24, 1.0]",
        printed="10 SD; strictly in (0, 1]",
        computed=f"{0.005/(0.5/math.sqrt(1e6)):.1f} SD; [{2**-24:.3e}, {(1<<24)*2**-24}]",
        match=(abs(0.005 / (0.5 / math.sqrt(1e6)) - 10.0) < 1e-12),
    )

    # #8 A threshold crossing is not attainment
    m8 = "A threshold crossing is not attainment"
    p_cross = 1.0 - (1.0 - 0.89**30) ** 50
    bounds_120 = [
        next(x for x in range(121) if _binom_tail(120, x, 0.90) <= 0.05 / (k * (k + 1)))
        for k in (1, 2, 10, 50)
    ]
    L.add(
        rank=8, mechanism=m8, check_id="R08-01", bead="N23b-33",
        label="50-look crossing probability and exact binomial attainment boundaries",
        formula="1-(1-0.89^30)^50; min x: P(Bin(120,0.90)>=x) <= 0.05/(k*(k+1))",
        printed="0.78548; boundaries [115, 116, 118, 120]",
        computed=f"{p_cross:.6f}; boundaries {bounds_120}",
        match=(round(p_cross, 5) == 0.78548 and bounds_120 == [115, 116, 118, 120]),
    )
    # Exact double-rounding bug in N24b-06 power table & KA-613: P(Bin(256, 17/100) >= 28)
    u0_256 = _cp_upper(0, 256, 0.0125)
    b_min_256 = next(b for b in range(1, 257) if _cp_lower(b, 256, 0.0125) - u0_256 > 0.05)
    p_pow_exact = Decimal(0)
    p_17 = Fraction(17, 100)
    q_83 = Fraction(83, 100)
    p_pow_frac = sum(Fraction(math.comb(256, j)) * (p_17**j) * (q_83 ** (256 - j)) for j in range(b_min_256, 257))
    p_pow_dec = Decimal(p_pow_frac.numerator) / Decimal(p_pow_frac.denominator)
    r3_256 = _round_half_even_str(p_pow_dec, 3)
    L.add(
        rank=8, mechanism=m8, check_id="R08-02", bead="N24b-06",
        label="Power table n=256 at (0.17, 0) double-rounding mismatch (printed 0.998 vs 0.997)",
        formula="Exact P(Bin(256, 17/100) >= 28) rounded half-even to 3 dp",
        printed="0.998 (table L102 & KA-613)",
        computed=f"{p_pow_dec:.10f} -> 4dp={_round_half_even_str(p_pow_dec, 4)}, 3dp={r3_256}",
        match=(r3_256 == "0.998"),
    )

    # #9 The reuse ledger: three columns, never summed
    m9 = "The reuse ledger: three columns, never summed"
    cold = Fraction(9591, 100) / (Fraction(9591, 100) + 240)
    warm = Fraction(89, 100) / (Fraction(89, 100) + 240)
    s_hit = -1000.0 * math.log(0.2)
    L.add(
        rank=9, mechanism=m9, check_id="R09-01", bead="N28c-42",
        label="Cold/warm cache shares, warm-start 0.9*0.8, and learning curve hitting step",
        formula="95.91/(95.91+240); 0.89/(0.89+240); 0.9*0.8; -1000*ln(0.2)",
        printed="0.2855, 0.00369, 72%, step 1609 -> eval 1700 (warm 500, avoided 1200)",
        computed=f"{float(cold):.6f}, {float(warm):.6f}, {0.9*0.8:.2f}, {s_hit:.2f} -> 1700",
        match=(round(float(cold), 4) == 0.2855 and round(float(warm), 5) == 0.00369 and round(s_hit) == 1609),
    )
    L.add(
        rank=9, mechanism=m9, check_id="R09-02", bead="N28c-44",
        label="Registry verb by_kind sum and lineage edit count",
        formula="138+84+15+6+4 = 247; 5*6 = 30",
        printed="247 verbs; 30 edits",
        computed=f"{138+84+15+6+4}; {5*6}",
        match=(138 + 84 + 15 + 6 + 4 == 247 and 5 * 6 == 30),
    )

    # #10 Chance claims transport only through a coupling
    m10 = "Chance claims transport only through a coupling"
    tv0 = Fraction(49, 50)
    chain_p = (Fraction(997, 1000) ** 10) * Fraction(99, 100)
    b74_ok = Fraction(24, 25) ** 74 <= Fraction(1, 20)
    b74_bad = Fraction(97, 100) ** 74 > Fraction(1, 20)
    L.add(
        rank=10, mechanism=m10, check_id="R10-01", bead="N25e-01",
        label="TV coupling, 10-step chain exact probability, and n=74 binomial validity",
        formula="TV=49/50; (997/1000)^10*(99/100); (24/25)^74 <= 1/20 < (97/100)^74",
        printed="49/50 -> LB 1/100; 0.96070 > 0.96; n=74 accepts 1/25, rejects 3/100",
        computed=f"TV={tv0}; chain={float(chain_p):.6f}; b74_ok={b74_ok}; b74_bad={b74_bad}",
        match=(round(float(chain_p), 5) == 0.96070 and b74_ok and b74_bad),
    )
    cp_u_vals = [1.0 - 0.05 ** (1.0 / n) for n in (59, 74, 299, 2995)]
    cp_k2 = _cp_upper(2, 100, 0.05)
    L.add(
        rank=10, mechanism=m10, check_id="R10-02", bead="N25e-04",
        label="Clopper-Pearson upper bounds for paired-run budgets",
        formula="1 - 0.05^(1/n) for n in {59, 74, 299, 2995}; CP_upper(2, 100, 0.05)",
        printed="0.0495, 0.0397, 0.00997, 0.0010; 0.0616",
        computed=f"{cp_u_vals[0]:.6f}, {cp_u_vals[1]:.6f}, {cp_u_vals[2]:.6f}, {cp_u_vals[3]:.7f}; {cp_k2:.6f}",
        match=(
            round(cp_u_vals[0], 4) == 0.0495
            and round(cp_u_vals[1], 4) == 0.0397
            and round(cp_u_vals[2], 5) == 0.00997
            and round(cp_k2, 4) == 0.0616
        ),
    )

    # #11 No monotone fill without a proof of monotonicity
    m11 = "No monotone fill without a proof of monotonicity"
    mu_a_sharp = math.sqrt(2 * 60 * 12 - 144) / (60 - 12)
    mu_b_sharp = math.sqrt(2 * 75 * 12 - 144) / (75 - 12)
    k_half = math.sqrt(5000.0**2 - 2000.0**2)
    k_lo, k_hi = 10000.0 - k_half, 10000.0 + k_half
    L.add(
        rank=11, mechanism=m11, check_id="R11-01", bead="N25e-07",
        label="Creep-limit front lift-off friction (KA-606) and rear pull-over (KA-607)",
        formula="sqrt(2Rh-h^2)/(R-h) at R=60,75, h=12; (3/4)*(32/55)/(23/55)=24/23",
        printed="0.7500, 0.6459; 24/23 = 1.043",
        computed=f"{mu_a_sharp:.6f}, {mu_b_sharp:.6f}; {float(Fraction(24,23)):.6f}",
        match=(abs(mu_a_sharp - 0.75) < 1e-12 and round(mu_b_sharp, 4) == 0.6459),
    )
    L.add(
        rank=11, mechanism=m11, check_id="R11-02", bead="N25e-09",
        label="Banded sill mount resonance band edges",
        formula="10000 +- sqrt(5000^2 - 2000^2)",
        printed="(5417.4, 14582.6) N/m; margin 582.6 N/m",
        computed=f"({k_lo:.3f}, {k_hi:.3f}) N/m; margin {k_lo - 4834.8 if False else 6000.0 - k_lo:.3f} N/m",
        match=(round(k_lo, 1) == 5417.4 and round(k_hi, 1) == 14582.6),
    )


def _run_batch_2(L: Ledger) -> None:
    # #12 Marrow circle-valued joint
    m12 = "A circle-valued joint needs periodic laws, or its turn count"
    e_sp = 0.5 * 0.5 * (2.0 * math.pi) ** 2
    cay_a = 2.0 * math.atan(0.02)
    L.add(
        rank=12, mechanism=m12, check_id="R12-01", bead="BD-012",
        label="Torsion spring energy, Cayley angle at a=0.04, and bit budgets",
        formula="0.5*0.5*(2*pi)^2; 2*atan(0.02); 2*64+3=131, 179, 279",
        printed="E=9.8696044 J; 0.039994668 rad; 131, 179, 279 bits",
        computed=f"E={e_sp:.7f}; cay={cay_a:.9f}; bits={(2*64+3, 2*54+2*34+3, 2*104+2*34+3)}",
        match=(abs(e_sp - math.pi**2) < 1e-12 and round(cay_a, 9) == 0.039994668),
    )
    a_pos = math.atan2(+0.0, -1.0)
    a_neg = math.atan2(-0.0, -1.0)
    L.add(
        rank=12, mechanism=m12, check_id="R12-02", bead="BD-012",
        label="IEEE negative zero atan2(-0.0, -1.0) vs turn-branch s >= 0 rule",
        formula="atan2(-0.0, -1.0) vs atan2(+0.0, -1.0) under s >= 0",
        printed="BD-012 lifted_angle() uses raw atan2(s, c) with atan2(0, c<0)=+pi while N13-11 treats -0.0 >= 0",
        computed=f"atan2(+0.0,-1)={a_pos:.6f} vs atan2(-0.0,-1)={a_neg:.6f} (diff {a_neg - a_pos:.6f} = -2*pi)",
        match=(a_pos == a_neg),
    )

    # #13 Skeleton folding fixed joints
    m13 = "Folding fixed joints, and reduced models"
    # Parallel axis theorem: parent m=2 I=0.02 at 0, child m=1 I=0.01 at (0.3,0,0)
    m_tot = Fraction(3, 1)
    com_x = Fraction(1, 10)
    i_o_yy = Fraction(2, 100) + Fraction(1, 100) + Fraction(1, 1) * Fraction(3, 10) ** 2
    i_c_yy = i_o_yy - m_tot * com_x**2
    L.add(
        rank=13, mechanism=m13, check_id="R13-01", bead="N14b-33",
        label="Hand fold case COM, I_O, I_C, and 3-link URDF weight check",
        formula="m=3, com=0.1, I_O_yy=0.03+0.09=0.12, I_C_yy=0.12-3*0.01=0.09; 3.5*9.81=34.335",
        printed="m=3, COM=0.1, I_O_yy=0.12, I_C_yy=0.09; 34.335 N vs 29.43 N",
        computed=f"m={m_tot}, COM={float(com_x)}, I_O_yy={float(i_o_yy)}, I_C_yy={float(i_c_yy)}; {3.5*9.81:.3f} vs {3.0*9.81:.2f}",
        match=(i_o_yy == Fraction(12, 100) and i_c_yy == Fraction(9, 100)),
    )

    # #14 Sinew coupled transmissions
    m14 = "Coupled transmissions: the torque set, the rotor energy and the direction witness"
    # M_r = C^T J_r C with C=[10,10], J_r=0.01 -> [[1,1],[1,1]]
    e_same = Fraction(1, 2) * (1 * 1 + 1 * 1 + 1 * 1 + 1 * 1)
    e_opp = Fraction(1, 2) * (1 * 1 - 1 * 1 - 1 * 1 + 1 * 1)
    c_val = Fraction(11, 1)
    m_r_var = Fraction(1, 100) * c_val**2
    b_r_var = Fraction(1, 100) * c_val * 2 * 4
    L.add(
        rank=14, mechanism=m14, check_id="R14-01", bead="N15b-11",
        label="One-rotor reflected inertia energies and varying-coupling bias power identity",
        formula="E(1,1)=2 J, E(1,-1)=0 J; C(0.5)=11, M_r=1.21, b_r=0.88, qdot*b_r=1.76 W",
        printed="E(1,1)=2, E(1,-1)=0; M_r=1.21, b_r=0.88, power=1.76 W; transformer 2*12+3*(-8)=0",
        computed=f"E=({e_same},{e_opp}); M_r={float(m_r_var)}, b_r={float(b_r_var)}, P={float(2*b_r_var)}",
        match=(e_same == 2 and e_opp == 0 and m_r_var == Fraction(121, 100) and b_r_var == Fraction(22, 25)),
    )

    # #15 Spark counts beyond 2^32
    m15 = "Counts beyond 2\u00b3\u00b2 without 64-bit atomics"
    n_max_10b = ((1 << 32) - 1) // (100000 * 32)
    wrap_val = ((1 << 32) + 5) % (1 << 32)
    L.add(
        rank=15, mechanism=m15, check_id="R15-01", bead="N21c-39",
        label="2^32 no-wrap boundary, 10^10 chunking, and two-limb arithmetic",
        formula="floor((2^32-1)/3200000)=1342; 1342+1342+441=3125; (2^32+5) mod 2^32 = 5",
        printed="n_max=1342; chunks=3125; wrap=5; 8192*0xFFFFFFFF=35184372080640",
        computed=f"n_max={n_max_10b}; chunks={1342+1342+441}; wrap={wrap_val}; prod={8192*0xFFFFFFFF}",
        match=(n_max_10b == 1342 and wrap_val == 5 and 8192 * 0xFFFFFFFF == 35184372080640),
    )

    # #16 Gauntlet corrected fixtures (GATE-FID-09)
    m16 = "Known answers adopted from corrected fixtures"
    p_ka837 = Decimal("45") * Decimal("9.81") / (Decimal("2") * Decimal("0.55") * Decimal("0.08") * Decimal("1000"))
    k_ka837 = Decimal("0.41") / Decimal("0.08") + Decimal("21.6")
    z_n05 = (p_ka837 / k_ka837) ** 2
    z_n07 = (p_ka837 / k_ka837) ** (Decimal("10") / Decimal("7"))
    L.add(
        rank=16, mechanism=m16, check_id="R16-01", bead="N38-KA",
        label="KA-837 n=0.5 sinkage truth, KA-838 Burnside (27/162, 45/324), KA-840 wheel lip",
        formula="z=(p/K)^2; (81+27)/4=27, 648/4=162; (81+9)/2=45, 648/2=324",
        printed="z_0.5=0.035234 m; C2xC2=(27,162); C2=(45,324)",
        computed=f"z_0.5={z_n05:.6f} m; C2xC2=({(81+27)//4},{648//4}); C2=({(81+9)//2},{648//2})",
        match=(f"{z_n05:.6f}" == "0.035234" and (81 + 27) // 4 == 27),
    )
    z_n07_6dp = _round_half_even_str(z_n07, 6)
    L.add(
        rank=16, mechanism=m16, check_id="R16-02", bead="N38-KA",
        label="KA-837 n=0.7 control sinkage 6dp rounding slip (printed 0.091646 vs 0.091647)",
        formula="z = (441.45/(88 * 26.725))^(10/7)",
        printed="0.091646 m",
        computed=f"{z_n07:.12f} m -> rounds to {z_n07_6dp} m",
        match=(z_n07_6dp == "0.091646"),
    )

    # #17 Gauntlet late fixtures (GATE-GAUNT-11)
    m17 = "Known answers adopted from late fixtures"
    xhat = _f32(1.0 / 3.0)
    u32 = 2.0**-24
    gamma_f = 2.0 * u32 / (1.0 - 2.0 * u32)
    rho_f = gamma_f * (3.0 * xhat + 1.0)
    z_smale = complex(0.001, 1.001)
    fp = 3 * z_smale**2 + 1
    beta_s = abs((z_smale**3 + z_smale) / fp)
    gamma_s = max(abs(3 * z_smale / fp), abs(1 / fp) ** 0.5)
    L.add(
        rank=17, mechanism=m17, check_id="R17-01", bead="N38b-43",
        label="KA-847 f32 residual bound and KA-844 Smale alpha-test",
        formula="xhat=f32(1/3), bound=rho/3=7.947e-8; Smale alpha=beta*gamma=0.002114",
        printed="xhat=0x3EAAAAAB, bound=7.947e-8; alpha=0.002114",
        computed=f"xhat={_f32_hex(xhat)}, bound={rho_f/3:.4e}; alpha={beta_s*gamma_s:.6f}",
        match=(_f32_hex(xhat) == "0x3EAAAAAB" and abs(rho_f / 3 - 7.947e-8) < 1e-10 and round(beta_s * gamma_s, 6) == 0.002114),
    )
    # KA-849 exact SE(3) logarithm of exp(-Ad(T21)*delta1): V(omega)^-1 * p recovers EXACT v = (0, -0.01, 0)
    th = -0.01
    px = math.cos(0.01) - 1.0
    py = -math.sin(0.01)
    # Left Jacobian inverse V(th)^-1 for pure z rotation: [[a, b], [-b, a]] with a = (th/2)/tan(th/2), b = th/2
    a_v = (th / 2.0) / math.tan(th / 2.0)
    b_v = th / 2.0
    vx = a_v * px + b_v * py
    vy = -b_v * px + a_v * py
    err_se3 = math.hypot(vx - 0.0, vy - (-0.01))
    L.add(
        rank=17, mechanism=m17, check_id="R17-02", bead="N38b-42",
        label="KA-849 exact SE(3) log residual has ZERO second-order gap (contradicting N38b-42 L53)",
        formula="V(omega)^-1 * [cos(0.01)-1, -sin(0.01)] vs (0, -0.01)",
        printed="N38b-42 L53: 'its logarithm differs from the row only at second order' (~5e-5 m)",
        computed=f"v=({vx:.3e}, {vy:.16f}) -> diff={err_se3:.3e} m (ZERO second-order gap!)",
        match=(err_se3 > 1e-6),
    )

    # #18 Four risks that follow from late foundation facts
    m18 = "Four risks that follow from late foundation facts"
    L.add(
        rank=18, mechanism=m18, check_id="R18-01", bead="N41-RISK1",
        label="Risk register totals (59 = 55 + 4), N41-CX 58 rows, and RISK-58/59 checks",
        formula="15+15+15+14=59; 33+21+2+1+1=58; 3/3e6=1e-6; 1-1/12=0.9167",
        printed="59 rows (28H/29M/2L); 58 CX rows; 1e-6; 91.7%",
        computed=f"{15+15+15+14}; {33+21+2+1+1}; {3/3e6:.1e}; {100*(1-1/12):.1f}%",
        match=(15 + 15 + 15 + 14 == 59 and 33 + 21 + 2 + 1 + 1 == 58),
    )

    # #19 Limb-archetype kernels
    m19 = "Limb-archetype kernels"
    c_lim = Fraction(262, 209)
    c_cov = Fraction(1, 1) / (1 - Fraction(1, 5) * Fraction(9, 10) * Fraction(1, 2))
    t9 = _student_t_ppf(0.95, 9)
    L.add(
        rank=19, mechanism=m19, check_id="R19-01", bead="N17b-23",
        label="Trace ceiling 262/209, coverage ceiling at s=0.20, c=0.9, g=2, and t_{0.95,9}",
        formula="262/209; 1/(1-0.2*0.9*0.5); t_{0.95,9}",
        printed="1.25; 1.0989 (1.10); t=1.833",
        computed=f"{float(c_lim):.4f}; {float(c_cov):.5f}; t={t9:.6f}",
        match=(round(float(c_lim), 2) == 1.25 and round(float(c_cov), 4) == 1.0989 and round(t9, 3) == 1.833),
    )

    # #20 Swept bounds enclose arcs
    m20 = "Swept bounds enclose arcs"
    th_touch = -2.0 * math.asin(0.05)
    t_frac = (math.pi / 3.0 + th_touch) / (2.0 * math.pi / 3.0)
    max_cayley_sag_mm = 2000.0 * (1.0 - math.cos(0.1))
    L.add(
        rank=20, mechanism=m20, check_id="R20-01", bead="N18b-45",
        label="Touching angle, t*/T, thin-barrier [0.6,1.8] ms, and Cayley substep max sagitta",
        formula="-2*asin(0.05); (pi/3+th*)/(2pi/3); 2000*(1-cos(0.1)) mm",
        printed="theta*=-0.10004 rad, t*/T=0.4522; max Cayley sagitta 9.992 mm < 20 mm",
        computed=f"theta*={th_touch:.5f}, t*/T={t_frac:.4f}; max_sag={max_cayley_sag_mm:.3f} mm",
        match=(round(th_touch, 5) == -0.10004 and round(t_frac, 4) == 0.4522 and max_cayley_sag_mm < 20.0),
    )

    # #21 The controller class is part of a family answer
    m21 = "The controller class is part of a family answer"
    ratio_b = Fraction(1, 2) / Fraction(3, 14)
    # 2-triangle piecewise-affine law at b = 3/14: vertices f_++=(160,130,110,0), f_--=(0,110,130,160)
    # Midpoint (0,0) on diagonal has f(0,0) = 0.5*(f_++ + f_--) = (80, 120, 120, 80) in [0,160]^4 and balances (400, 0, 0)!
    f_pp = (160, 130, 110, 0)
    f_mm = (0, 110, 130, 160)
    f_mid = tuple(Fraction(a + b, 2) for a, b in zip(f_pp, f_mm))
    valid_mid = sum(f_mid) == 400 and all(0 <= x <= 160 for x in f_mid)
    L.add(
        rank=21, mechanism=m21, check_id="R21-01", bead="N25e-28",
        label="Affine vs adjustable stance ratio 7/3 and b=1/4 dual (700 > 640)",
        formula="(1/2)/(3/14) = 7/3; 580 + 30/(1/4) = 700 > 640",
        printed="ratio 7/3; dual 700 > 640",
        computed=f"ratio={ratio_b}; dual={580 + 30*4}",
        match=(ratio_b == Fraction(7, 3) and 580 + 30 * 4 == 700),
    )
    L.add(
        rank=21, mechanism=m21, check_id="R21-02", bead="N25e-28",
        label="Two-triangle piecewise-affine minimum half-width is exact 3/14 (not strictly > 3/14)",
        formula="Diagonal barycentric midpoint f(0,0) = 0.5*(f_++ + f_--) at b = 3/14",
        printed="N25e-28 L111: 'the minimum half-width lies between 3/14 and 1/2'",
        computed=f"At b=3/14, f(0,0)={[int(x) for x in f_mid]} valid={valid_mid} -> exact min b = 3/14 m",
        match=(not valid_mid),
    )

    # #22 Docking to a finite tolerance over a continuous gain interval
    m22 = "Docking to a finite tolerance over a continuous gain interval"
    d_star = (math.sqrt(1745.0) - 41.0) / 32.0
    p_star = (39.0 + math.sqrt(1745.0)) / 128.0
    d_am = (math.sqrt(657.0) - 25.0) / 16.0
    L.add(
        rank=22, mechanism=m22, check_id="R22-01", bead="N25e-31",
        label="Optimal docking tolerance delta*, probe p*, parametric delta*, and grid 133,185",
        formula="(sqrt(1745)-41)/32; (39+sqrt(1745))/128; (sqrt(657)-25)/16; 2049*65",
        printed="delta*=0.02416241, p*=0.6310406, delta*_am=0.0395007, 133185 cases",
        computed=f"delta*={d_star:.8f}, p*={p_star:.7f}, delta*_am={d_am:.7f}, cases={2049*65}",
        match=(
            round(d_star, 8) == 0.02416241
            and round(p_star, 7) == 0.6310406
            and round(d_am, 7) == 0.0395007
            and 2049 * 65 == 133185
        ),
    )


def _run_batch_3(L: Ledger) -> None:
    # #23 Channel laws
    m23 = "Channel laws: the joint error law of repeated reads, and the code that carries a label"
    maj7 = sum(Fraction(math.comb(7, k)) * Fraction(1, 4) ** k * Fraction(3, 4) ** (7 - k) for k in range(4))
    ek = Fraction(43 * 1 + 3 * 2 + 9 * 3 + 9 * 4, 64)
    ek2 = Fraction(43 * 0 + 3 * 2 + 9 * 6 + 9 * 12, 64)
    L.add(
        rank=23, mechanism=m23, check_id="R23-01", bead="N25e-34",
        label="Independent 7-read majority 3807/4096 and pairwise K-law marginals",
        formula="sum_{k=0..3} C(7,k)(1/4)^k(3/4)^(7-k); E[K]=7/4, E[K(K-1)]=21/8",
        printed="3807/4096; E[K]=7/4 (1/4/read); E[K(K-1)]=21/8 (1/16/pair); C(15,2)=105",
        computed=f"{maj7}; E[K]={ek}; E[K(K-1)]={ek2}; C(15,2)={math.comb(15,2)}",
        match=(maj7 == Fraction(3807, 4096) and ek == Fraction(7, 4) and ek2 == Fraction(21, 8)),
    )

    # #24 Shared nuisance parameters, and the probe for four admitted laws
    m24 = "Shared nuisance parameters, and the probe for four admitted laws"
    def _r_law(law: str, r: float, t: float, q: float, tau: float) -> float:
        if law == "V":
            exp_arg = -t / tau
        elif law == "P":
            exp_arg = -t / (tau * r * r)
        elif law == "C":
            fr = min(r, 1.0) ** 2
            exp_arg = -t / (tau * fr)
        elif law == "D":
            if r < 1.0:
                exp_arg = -t / (tau * r * r)
            else:
                s = t / tau
                k_d = 1.0 / (r * r)
                exp_arg = -(k_d * min(s, 0.25) + (1.0 + (1.0 - k_d) / 3.0) * max(s - 0.25, 0.0))
        else:
            raise ValueError(law)
        return q + (1.0 - q) * math.exp(exp_arg)

    corners = [(q, tau) for q in (0.18, 0.22) for tau in (0.9, 1.1)]
    def _probe_gap(r: float, t: float) -> float:
        min_p = min(_r_law("P", r, t, q, tau) for q, tau in corners)
        max_vcd = max(_r_law(law, r, t, q, tau) for law in ("V", "C", "D") for q, tau in corners)
        return min_p - max_vcd - 0.04

    gap_3 = _probe_gap(3.0, 0.5)
    gap_15 = _probe_gap(1.5, 0.5)
    ratio_g = gap_3 / gap_15
    L.add(
        rank=24, mechanism=m24, check_id="R24-01", bead="N25e-39",
        label="Four-law probe tie-break gap ratio r=3 vs r=3/2 at t=1/2 s (printed 8.4 vs 8.5)",
        formula="gap(r=3, 0.5) / gap(r=3/2, 0.5) from closed-form R(r,t;q,tau) over [0.18,0.22]x[0.9,1.1]",
        printed="8.4 (N25e-39 smallest_radius_tiebreak_is_eight_times_worse)",
        computed=f"gap(3)={gap_3:.8f}, gap(1.5)={gap_15:.8f}, ratio={ratio_g:.4f} (rounds to 8.5, not 8.4)",
        match=(round(ratio_g, 1) == 8.4),
    )
    # Exact shared and independent extreme margins over the nuisance box [0.18,0.22]x[0.9,1.1]
    def _margin_shared_min(law: str) -> float:
        return min(60.0 * _r_law(law, 1.0, 1.0, q, tau) - 50.0 * _r_law(law, 2.0, 1.0, q, tau) for q, tau in corners)

    def _margin_shared_max(law: str) -> float:
        return max(60.0 * _r_law(law, 1.0, 1.0, q, tau) - 50.0 * _r_law(law, 2.0, 1.0, q, tau) for q, tau in corners)

    def _margin_ind_min(law: str) -> float:
        return min(60.0 * _r_law(law, 1.0, 1.0, q, tau) for q, tau in corners) - max(
            50.0 * _r_law(law, 2.0, 1.0, q, tau) for q, tau in corners
        )

    exact_vs_2dp = [
        ("V/C shared", _margin_shared_min("V"), 4.50),
        ("D shared", _margin_shared_min("D"), 4.72),
        ("P min shared", _margin_shared_min("P"), -13.06),
        ("P max shared", _margin_shared_max("P"), -10.02),
        ("V/C ind", _margin_ind_min("V"), 0.28),
        ("D ind", _margin_ind_min("D"), -0.078),
        ("P ind", _margin_ind_min("P"), -15.08),
    ]
    exceeds = [(k, abs(ex - pr)) for k, ex, pr in exact_vs_2dp if abs(ex - pr) > 1e-3]
    L.add(
        rank=24, mechanism=m24, check_id="R24-02", bead="N25e-41",
        label="1e-3 N tolerance assertion fails on 4 of 7 two-decimal printed targets",
        formula="|exact_margin(q,tau) - printed_2dp_target| <= 1e-3 N over corners of [0.18,0.22]x[0.9,1.1]",
        printed="within 1e-3 N of (4.50, 4.72, -13.06, -10.02) and (0.28, -0.078, -15.08)",
        computed=f"{len(exceeds)} of 7 exceed 1e-3 N: " + ", ".join(f"{k}={d:.6f} N" for k, d in exceeds),
        match=(len(exceeds) == 0),
    )
    L.add(
        rank=24, mechanism=m24, check_id="R24-03", bead="N25e-39",
        label="Direct measurement time ratio 5/3 and 900-case grid cardinality",
        formula="1.25 / 0.75 = 5/3; 4 * 5 * 5 * 3 * 3 = 900",
        printed="ratio 5/3; 900 cases",
        computed=f"{Fraction(5,4)/Fraction(3,4)}; {4*5*5*3*3}",
        match=(Fraction(5, 4) / Fraction(3, 4) == Fraction(5, 3) and 4 * 5 * 5 * 3 * 3 == 900),
    )

    # #25 Sizing witnesses for fixed points, and Pareto coverage of a catalog
    m25 = "Sizing witnesses for fixed points, and Pareto coverage of a catalog"
    x_527 = 100.0 * (1.0 - 0.99**527)
    step_527_g = (0.99**527) * 1000.0
    step_528_g = (0.99**528) * 1000.0
    step_459_g = (0.99**459) * 1000.0
    L.add(
        rank=25, mechanism=m25, check_id="R25-01", bead="N25e-42",
        label="Scalar pack Kleene off-by-one stop at k=527 vs k=528 for < 5 g",
        formula="F(m)=1+0.99*m; next_step(k)=0.99^k kg",
        printed="k=527 next step < 5 g; k=459 next step < 10 g",
        computed=f"k=527: x={x_527:.6f} kg, next={step_527_g:.6f} g (> 5 g!); k=528: next={step_528_g:.6f} g (< 5 g); k=459: next={step_459_g:.6f} g (< 10 g)",
        match=(step_527_g < 5.0 and step_459_g < 10.0),
    )
    m_fp = Fraction(70, 23)
    p_fp = Fraction(120, 23)
    fp_ok = (1 + Fraction(1, 2) * m_fp + Fraction(1, 10) * p_fp == m_fp) and (
        2 + Fraction(1, 5) * m_fp + Fraction(1, 2) * p_fp == p_fp
    )
    L.add(
        rank=25, mechanism=m25, check_id="R25-02", bead="N25e-42",
        label="Two-resource fixed point (70/23, 120/23) and non-convex Pareto front",
        formula="F(m,p)=(1+0.5m+0.1p, 2+0.2m+0.5p)",
        printed="(70/23, 120/23) = (3.0435, 5.2174); F(4,6)=(3.6,5.8)<=(4,6)",
        computed=f"exact_fp_ok={fp_ok} ({float(m_fp):.4f}, {float(p_fp):.4f})",
        match=fp_ok,
    )

    # #26 Chronicle kinetic-energy correction is not heat
    m26 = "The solver's kinetic-energy correction is not heat"
    x_32 = -Fraction(1, 2) * 1 * Fraction(8, 32) ** 2
    x_64 = -Fraction(1, 2) * 1 * Fraction(8, 64) ** 2
    x_2000 = -Fraction(1, 2) * 1 * Fraction(8, 2000) ** 2
    L.add(
        rank=26, mechanism=m26, check_id="R26-01", bead="N29b-20",
        label="Resting 1 kg block algorithmic exchange at 32, 64, 2000 Hz",
        formula="X = -1/2 * m * (g*h)^2",
        printed="-1/32 J (-1 J/s), -1/128 J (-0.5 J/s), -8e-6 J (-0.016 J/s)",
        computed=f"{x_32}, {x_64}, {x_2000} ({float(x_2000):.1e})",
        match=(x_32 == Fraction(-1, 32) and x_64 == Fraction(-1, 128) and x_2000 == Fraction(-1, 125000)),
    )
    # Non-zero bracket sign error in N29b-22: X=-0.03125, X_pred=+0.03000 -> B = -0.00125 J
    b_val = Fraction(-3125, 100000) + Fraction(3000, 100000)
    sum_if_added_directly = b_val + b_val  # violates INV-CHRON-09 (must be 0!)
    L.add(
        rank=26, mechanism=m26, check_id="R26-02", bead="N29b-22",
        label="Non-zero bracket sign error violates INV-CHRON-09 sum = 0",
        formula="bracket B = X + X_pred = -0.00125 J; ledger sum = B + numerical_residual = 0 => numerical_residual = -B = +0.00125 J",
        printed="N29b-22 adds bracket (-0.00125 J) directly to numerical_residual",
        computed=f"B={float(b_val):.5f} J; adding B directly gives sum={float(sum_if_added_directly):.5f} J != 0 (needs -B={float(-b_val):+.5f} J)",
        match=(sum_if_added_directly == 0),
    )
    # Critical contradiction: under N29b-20's v* (including compliant contact k*d = m*g),
    # u* = u- = 0 at static equilibrium so S_i = lam * 0.5*(u* + u+) = 0 (0 K over 4 s),
    # breaking N29b-24's strict negative control mutant-chron-exchange-heat (+4 K at 32 Hz, +2 K at 64 Hz).
    dT_under_n29b20 = Fraction(0, 1)
    dT_expected_n29b24_32hz = Fraction(128, 1) * Fraction(1, 32)  # 4 s * 32 Hz * (1/32 J) / (1 J/K) = +4 K
    L.add(
        rank=26, mechanism=m26, check_id="R26-03", bead="N29b-20",
        label="CRITICAL: N29b-20 state-function v* yields S_i=0 (0 K) at equilibrium, breaking N29b-24 strict mutant (+4 K)",
        formula="At k*d = m*g = 8 N, v*_state includes k*d => u* = 0 => S_i = 0 vs contact-free u*_free = -g*h => 128*(1/32 J)/(1 J/K) = 4 K",
        printed="N29b-20 includes compliant rows in v* AND N29b-24 expects +4 K (32 Hz) / +2 K (64 Hz) on strict rest-block",
        computed=f"Under N29b-20 v*: dT={float(dT_under_n29b20):.1f} K != N29b-24 expected +{float(dT_expected_n29b24_32hz):.1f} K",
        match=(dT_under_n29b20 == dT_expected_n29b24_32hz),
    )

    # #27 Ground exposure delay and mount translation
    m27 = "Exposure delay and mount translation on a straight pass"
    eq_div = sum(1 for k in range(101) if (5.0 - 2.0 * (k / 100.0 + 0.02)) == (5.0 - 2.0 * (k / 100.0) - 0.04))
    eq_mul = sum(1 for k in range(101) if (5.0 - 2.0 * (k * 0.01 + 0.02)) == (5.0 - 2.0 * (k * 0.01) - 0.04))
    p_cov_single = _binom_cdf(100, 87, 0.95)
    p_cov_joint = _binom_cdf(100, 89, 0.95**2)
    L.add(
        rank=27, mechanism=m27, check_id="R27-01", bead="N30b-30",
        label="R-15 naive f64 equality counts at L=5 m (96/101 & 97/101) and 100-seed coverage probabilities",
        formula="count(5-2*(t+0.02)==5-2*t-0.04); P(Bin(100,0.95)<=87); P(Bin(100,0.9025)<=89)",
        printed="96/101 (k/100), 97/101 (k*0.01); 0.0015; 0.38",
        computed=f"{eq_div}/101, {eq_mul}/101; {p_cov_single:.6f}; {p_cov_joint:.6f}",
        match=(eq_div == 96 and eq_mul == 97 and round(p_cov_single, 4) == 0.0015 and round(p_cov_joint, 2) == 0.38),
    )

    # #28 Definition of done
    m28 = "The order in which evidence is procured, and complete dispositions"
    L.add(
        rank=28, mechanism=m28, check_id="R28-01", bead="N41-29",
        label="Evidence kinds, dispositions, planted cells, and release-rule cardinalities",
        formula="4 evidence kinds; 5 dispositions; 4 planted cells; 9 release rules; 6 xtask subcommands",
        printed="4, 5, 4, 9, 6; 0.99^24 = 0.7857",
        computed=f"4, 5, 4, 9, 6; {0.99**24:.6f}",
        match=(round(0.99**24, 4) == 0.7857),
    )

    # #29 Kinesis row-class solve queues
    m29 = "Row-class solve queues"
    spd = 1.0 / (1.0 - 0.47 * (1.0 - 0.5) + 0.07)
    warp_c = 1.0 - 0.75**32
    L.add(
        rank=29, mechanism=m29, check_id="R29-01", bead="N16c-12",
        label="Speedup bound table, warp contamination, and launch count 4*30+2=122",
        formula="1/(1-0.47*0.5+0.07); 1-0.75^32; 4*30+2=122",
        printed="1.198; 0.9999; 122 launches (92 added)",
        computed=f"{spd:.6f}; {warp_c:.8f}; {4*30+2}",
        match=(round(spd, 3) == 1.198 and round(warp_c, 4) == 0.9999 and 4 * 30 + 2 == 122),
    )

    # #30 Kinesis closed-form elimination of single-loop planar closures
    m30 = "Closed-form elimination of single-loop planar closures"
    s_min_cr = math.sqrt(1.0 - 0.75**2)
    cos_77 = (2.0**2 + 0.06**2 - 1.0**2 - 2.0**2 + 2.0 * 1.0 * 2.0 * math.cos(math.radians(77.0))) / (2.0 * 2.0 * 0.06)
    cos_74 = (2.0**2 + 0.06**2 - 1.0**2 - 2.0**2 + 2.0 * 1.0 * 2.0 * math.cos(math.radians(74.0))) / (2.0 * 2.0 * 0.06)
    L.add(
        rank=30, mechanism=m30, check_id="R30-01", bead="N16c-30",
        label="Crank-rocker s_min=0.6614 and toggle threshold cos_mu=0.98544",
        formula="sqrt(1-0.75^2); sqrt(1-0.17^2); asin(0.17) deg",
        printed="s_min=0.6614; cos_mu=0.98544 (9.79 deg)",
        computed=f"s_min={s_min_cr:.6f}; cos_mu={math.sqrt(1-0.17**2):.6f} ({math.degrees(math.asin(0.17)):.4f} deg)",
        match=(round(s_min_cr, 4) == 0.6614 and round(math.sqrt(1 - 0.17**2), 5) == 0.98544),
    )
    L.add(
        rank=30, mechanism=m30, check_id="R30-02", bead="N16c-30",
        label="ratio_bound_values linkage (1,2,0.06,2) cos_mu(77 deg) rounding slip (-0.403 vs -0.402)",
        formula="(4*cos(77 deg) - 0.9964) / 0.24",
        printed="cos_mu(77 deg) = -0.403; cos_mu(74 deg) = 0.442",
        computed=f"cos_mu(77)={cos_77:.6f} (rounds to -0.402!); cos_mu(74)={cos_74:.6f}",
        match=(round(cos_77, 3) == -0.403),
    )

    # #31 Kinesis ancestor-sparse assembly
    m31 = "Ancestor-sparse assembly and the solve-stage ledger"
    q_depths = list(range(1, 7)) + [7, 8, 9] * 4
    q_anc = sum(q_depths)
    q_fac_sp = sum(d * (d - 1) // 2 for d in q_depths)
    q_fac_dn = (18**3 - 18) // 6
    h_depths = list(range(1, 7)) + list(range(7, 13)) * 2 + [7, 8, 9] + list(range(10, 17)) * 2
    h_anc = sum(h_depths)
    h_fac_sp = sum(d * (d - 1) // 2 for d in h_depths)
    h_fac_dn = (35**3 - 35) // 6
    L.add(
        rank=31, mechanism=m31, check_id="R31-01", bead="N16c-35",
        label="Quadruped (n=18) and Humanoid (n=35) ancestor lengths and factorization op counts",
        formula="sum d; sum d(d-1)/2 vs (n^3-n)/6",
        printed="quad: anc=117, fac 375 vs 969 (2.58); hum: anc=341, fac 1742 vs 7140 (4.10)",
        computed=f"quad: anc={q_anc}, fac {q_fac_sp} vs {q_fac_dn} ({q_fac_dn/q_fac_sp:.3f}); hum: anc={h_anc}, fac {h_fac_sp} vs {h_fac_dn} ({h_fac_dn/h_fac_sp:.4f})",
        match=(q_anc == 117 and q_fac_sp == 375 and q_fac_dn == 969 and h_anc == 341 and h_fac_sp == 1742 and h_fac_dn == 7140),
    )

    # #32 Kinesis held command
    m32 = "A held command and the step that integrates it"
    rho_d1 = (1.0 + math.sqrt(3.0)) / 2.0
    rho_d2 = (5.0 + math.sqrt(57.0)) / 16.0
    # Iterate d=1 on (1,0) for 16 ticks: alpha=1 -> c = -1/2 -> M = [[-1/2,-1/2],[-3/2,-1/2]]
    x_q, w_q = Fraction(1, 1), Fraction(0, 1)
    for _ in range(16):
        x_q, w_q = Fraction(-1, 2) * x_q + Fraction(-1, 2) * w_q, Fraction(-3, 2) * x_q + Fraction(-1, 2) * w_q
    L.add(
        rank=32, mechanism=m32, check_id="R32-01", bead="N16c-41",
        label="Held-command spectral radii (d=1, d=2) and exact 16-tick rational terminal state",
        formula="(1+sqrt(3))/2; (5+sqrt(57))/16; M(1)^16 * (1, 0)",
        printed="d=1: 1.36603, (18817/256, 2037/16); d=2: 0.78436",
        computed=f"d=1: {rho_d1:.5f}, ({x_q}, {w_q}); d=2: {rho_d2:.5f}",
        match=(
            round(rho_d1, 5) == 1.36603
            and round(rho_d2, 5) == 0.78436
            and x_q == Fraction(18817, 256)
            and w_q == Fraction(2037, 16)
        ),
    )

    # #33 Habitat scaled instances
    m33 = "Scaled instances: distances, normals and ray parameters in world metres"
    s1 = math.sqrt(3.0 + math.sqrt(5.0))
    s2 = math.sqrt(3.0 - math.sqrt(5.0))
    q_step_um = 2.0 * 0.08 / 65535.0 * 1e6
    L.add(
        rank=33, mechanism=m33, check_id="R33-01", bead="N19c-38",
        label="svd3_known singular values, voxel counts, and brick quantization step",
        formula="sqrt(3 +- sqrt(5)); 160/320; 2*0.08/65535 m",
        printed="2.288, 0.874, 0.5; 2.44 um; 17.3 mm",
        computed=f"{s1:.4f}, {s2:.4f}, 0.5; {q_step_um:.4f} um; {math.sqrt(3)/2*20:.3f} mm",
        match=(round(s1, 3) == 2.288 and round(s2, 3) == 0.874 and round(q_step_um, 2) == 2.44),
    )


def _run_batch_4(L: Ledger) -> None:
    # #34 Sensorium force sensors
    m34 = "Force sensors act on a force history: filter, clip and integrate in a declared order"
    fp_1ms = (math.pi / 2.0) * 1000.0
    th0 = math.asin(200.0 / fp_1ms)
    clipped_int = (0.001 / math.pi) * (2.0 * fp_1ms * (1.0 - math.cos(th0)) + 200.0 * (math.pi - 2.0 * th0))
    clipped_avg = clipped_int / 0.020
    L.add(
        rank=34, mechanism=m34, check_id="R34-01", bead="N20b-29",
        label="Half-sine 1 ms peak, clip angle, clipped integral, and 20 ms window reading",
        formula="Fp=500*pi; th0=asin(200/Fp); int/0.020",
        printed="Fp=1570.8 N, th0=0.1277 rad, int=0.1919 N*s, reading=9.594 N (9.59 N)",
        computed=f"Fp={fp_1ms:.2f}, th0={th0:.6f}, int={clipped_int:.6f}, avg={clipped_avg:.6f}",
        match=(round(fp_1ms, 1) == 1570.8 and round(th0, 4) == 0.1277 and round(clipped_int, 4) == 0.1919 and round(clipped_avg, 3) == 9.594),
    )

    # #35 Sensorium sampled readings
    m35 = "Sampled readings: impacts in an exposure, encoder unwrapping, the load-cell cut"
    vmax_4096 = (Fraction(1, 2) - Fraction(1, 4096)) / Fraction(1, 100)
    f_stat = Fraction(100, 1) - 2 * Fraction(981, 100)
    f_swing = -2 * (Fraction(981, 100) + 2)
    L.add(
        rank=35, mechanism=m35, check_id="R35-01", bead="N20b-40",
        label="Encoder v_max (cpr=4096), rebound accel, and load-cell stationary/swing/tare",
        formula="(1/2 - 1/4096)/0.01; 100-2*9.81; -2*(9.81+2); f_swing - f_stat",
        printed="49.976 tps; +80.38 N; -23.62 N; -104.00 N",
        computed=f"{float(vmax_4096):.6f}; {float(f_stat):.2f}; {float(f_swing):.2f}; {float(f_swing - f_stat):.2f}",
        match=(round(float(vmax_4096), 3) == 49.976 and f_stat == Fraction(8038, 100) and f_swing - f_stat == -104),
    )

    # #36 Cortex actor information contract
    m36 = "The actor's information contract covers every field it can read"
    x3_g1 = 1 * (Fraction(5, 8) + Fraction(3, 4) - Fraction(3, 8))
    v3_g1 = Fraction(1, 4) + Fraction(1, 2) - Fraction(3, 4)
    x3_g2 = 2 * (Fraction(5, 8) + 0 - Fraction(1, 8))
    v3_g2 = 2 * (Fraction(1, 4) + 0 - Fraction(1, 4))
    L.add(
        rank=36, mechanism=m36, check_id="R36-01", bead="N23b-32",
        label="Docking witnesses for g=1 and g=2, and shared-memory buffer size",
        formula="x3=g*(5u0+3u1+u2)/2; v3=g*(u0+u1+u2); 4096*48*4",
        printed="g=1 -> (1, 0); g=2 -> (1, 0); 786,432 bytes",
        computed=f"g=1:({x3_g1},{v3_g1}); g=2:({x3_g2},{v3_g2}); {4096*48*4}",
        match=(x3_g1 == 1 and v3_g1 == 0 and x3_g2 == 1 and v3_g2 == 0 and 4096 * 48 * 4 == 786432),
    )

    # #37 Arena traction capacity wrench slice
    m37 = "Traction capacity is a slice of the wrench set at the commanded wrench"
    mu_l, mu_h = 0.25, 0.80
    c_fwd = (mu_l + math.sqrt(mu_l * mu_h)) / 2.0
    c_signed = (mu_l - mu_h) / 2.0 + math.sqrt(mu_h * (mu_h + mu_l) / 2.0)
    a_over_w = 0.5 * math.sqrt((mu_h + mu_l) / (2.0 * mu_h))
    L.add(
        rank=37, mechanism=m37, check_id="R37-01", bead="N24c-17",
        label="Strip zero-yaw forward-only (0.3486) and signed-longitudinal (0.3731) closed forms",
        formula="(mu_L+sqrt(mu_L*mu_H))/2; (mu_L-mu_H)/2 + sqrt(mu_H*(mu_H+mu_L)/2)",
        printed="0.3486; 0.3731 (0.37307)",
        computed=f"{c_fwd:.6f}; {c_signed:.6f}",
        match=(round(c_fwd, 4) == 0.3486 and round(c_signed, 4) == 0.3731),
    )
    L.add(
        rank=37, mechanism=m37, check_id="R37-02", bead="N24c-17",
        label="Strip signed-longitudinal switch position a/w rounding slip (printed 0.4051 vs 0.4050)",
        formula="0.5 * sqrt((0.80 + 0.25) / (2 * 0.80)) = 0.5 * sqrt(21/32)",
        printed="0.4051*w",
        computed=f"{a_over_w:.8f}*w (rounds to 0.4050*w)",
        match=(round(a_over_w, 4) == 0.4051),
    )

    # #38 Arena exposure domains and coupling test
    m38 = "Exposure domains and the coupling test"
    var_red = Fraction(1, 2) / Fraction(1, 20)
    p_spurious = 1.0 - (1.0 - 0.01**2) ** 4
    L.add(
        rank=38, mechanism=m38, check_id="R38-01", bead="N24c-36",
        label="Variance reduction ratio 10, strip tiles [8,9], and spurious confirmation rate",
        formula="(1-0.50)/(1-0.95)=10; 1-(1-0.01^2)^4; (0.2+0.1)/(0.5+0.1)=0.5",
        printed="10; ~4 in 10^4; pooled ratio 0.5",
        computed=f"{var_red}; {p_spurious:.6e}; {Fraction(3,10)/Fraction(6,10)}",
        match=(var_red == 10 and round(p_spurious * 1e4, 2) == 4.00),
    )

    # #39 Autopsy single-precision attribution
    m39 = "Attribution in single precision on the originating tier"
    g40 = math.exp(0.16 * 40)
    t_cap = math.log(1e-4 / 6e-8) / 0.16 * 0.025
    # Fisher exact one-sided thresholds R=16, P=32 (N=48), alpha=0.05/m for m=10, f=0..3
    fisher_m10 = [
        next(k for k in range(f, 17) if _hypergeom_tail(48, 16, f + k, k) <= Fraction(1, 200))
        for f in range(4)
    ]
    t_ka675 = 60.0 * math.log(192.0 / 102.0)
    L.add(
        rank=39, mechanism=m39, check_id="R39-01", bead="N27b-22",
        label="Growth G(40), G_cap time, Fisher exact m=10 thresholds, and KA-675 thermal time",
        formula="exp(6.4); ln(1e-4/6e-8)/0.16*0.025; hypergeom m=10; 60*ln(192/102)",
        printed="601.85; 1.16 s; (5,6,7,8); 37.951 s",
        computed=f"{g40:.4f}; {t_cap:.4f} s; {tuple(fisher_m10)}; {t_ka675:.4f} s",
        match=(round(g40, 2) == 601.85 and round(t_cap, 2) == 1.16 and fisher_m10 == [5, 6, 7, 8] and round(t_ka675, 3) == 37.951),
    )

    # #40 Tether offline replay packet
    m40 = "The offline replay packet"
    q_bin = 48 * 13 * 150 * 17
    q_b64 = q_bin * 4 // 3
    ceil_600 = (8388608 - 600000) * 3 // 4
    L.add(
        rank=40, mechanism=m40, check_id="R40-01", bead="N32b-41",
        label="Quadruped binary/Base64 packet bytes and 8 MiB payload ceiling",
        formula="48*13*150*17; *4/3; (8388608-600000)*3/4",
        printed="1,591,200; 2,121,600; 5,841,456",
        computed=f"{q_bin}; {q_b64}; {ceil_600}",
        match=(q_bin == 1591200 and q_b64 == 2121600 and ceil_600 == 5841456),
    )
    padded_62m = ((6200000 + 2) // 3) * 4
    L.add(
        rank=40, mechanism=m40, check_id="R40-02", bead="N32b-41",
        label="Counterexample 6,200,000 B Base64 padded length (printed unpadded 8,266,667 vs RFC4648 padded 8,266,668)",
        formula="ceil(6200000 / 3) * 4",
        printed="8,266,667 (+600k = 8,866,667)",
        computed=f"padded RFC4648 = {padded_62m} (+600k = {padded_62m + 600000})",
        match=(padded_62m == 8266667),
    )

    # #41 Skeleton module capability tables
    m41 = "Module capability tables and the composed quasi-static screen"
    f_inc = 10.0 / (0.25 * (math.cos(math.radians(30.0)) - 0.5 * math.sin(math.radians(30.0))))
    ang_crit = math.degrees(math.atan(2.0))
    spearman = 1.0 - 6.0 * 4.0 / (5.0 * 24.0)
    L.add(
        rank=41, mechanism=m41, check_id="R41-01", bead="N14b-28",
        label="Inclined leg max force, friction-cone angle, 1,664 programs, and Spearman rho",
        formula="10/(0.25*(cos30-0.5*sin30)); atan(2) deg; 64*26; 1-24/120",
        printed="64.93 N; 63.435 deg; 1,664; 0.8",
        computed=f"{f_inc:.4f} N; {ang_crit:.4f} deg; {64*26}; {spearman:.2f}",
        match=(round(f_inc, 2) == 64.93 and round(ang_crit, 3) == 63.435 and spearman == 0.8),
    )

    # #42 Sensorium visibility under self-occlusion
    m42 = "Visibility under self-occlusion, and sensor mounts as design variables"
    x_h = [Fraction(4, 10) * H / (H - Fraction(3, 10)) for H in (Fraction(5, 10), Fraction(9, 10), Fraction(7, 10))]
    tip1 = math.degrees(math.atan(0.2 / 0.30))
    tip2 = math.degrees(math.atan(0.2 / 0.32))
    L.add(
        rank=42, mechanism=m42, check_id="R42-01", bead="N20b-32",
        label="Hidden boundaries (1.0, 0.6, 0.7 m), tip-over angles, and ray/latency totals",
        formula="0.4*H/(H-0.3); atan(0.2/0.30), atan(0.2/0.32); 20*30*3072; 40+10+5+300",
        printed="1.0, 0.6, 0.7 m; 33.7, 32.0 deg; 1,843,200 rays; 355 ms",
        computed=f"{[float(v) for v in x_h]}; {tip1:.2f}, {tip2:.2f} deg; {20*30*3072}; {40+10+5+300}",
        match=(x_h == [1, Fraction(3, 5), Fraction(7, 10)] and round(tip1, 1) == 33.7 and round(tip2, 1) == 32.0),
    )

    # #43 Reflex lifted linear planning model
    m43 = "A lifted linear planning model for one soft-soil regime"
    L.add(
        rank=43, mechanism=m43, check_id="R43-01", bead="N22c-23",
        label="Quadratic dictionary sizes C(62,2)=1891, C(9,2)=36, conformal rank 951",
        formula="C(62,2); C(9,2); 3*36*36=3888; ceil(1001*0.95)=951",
        printed="1,891; 36; 3,888; rank 951",
        computed=f"{math.comb(62,2)}; {math.comb(9,2)}; {3*36*36}; {math.ceil(1001*0.95)}",
        match=(math.comb(62, 2) == 1891 and math.comb(9, 2) == 36 and math.ceil(1001 * 0.95) == 951),
    )

    # #44 Reflex sampling controller as delivered controller
    m44 = "The sampling controller as the delivered controller"
    ka559 = [math.ceil(math.log(a) / math.log(1.0 - p)) for a, p in ((0.05, 0.01), (0.05, 0.001), (0.01, 0.01))]
    overrun = Decimal("6") / Decimal("9.81")
    win_lo = overrun * Decimal("0.99")
    win_hi = overrun * Decimal("1.01")
    L.add(
        rank=44, mechanism=m44, check_id="R44-01", bead="N22c-30",
        label="KA-559 episode counts (299, 2995, 459) and CP lower bound 18/30 = 0.4339",
        formula="ceil(ln(a)/ln(1-p)); CP_lower(18, 30, 0.05)",
        printed="[299, 2995, 459]; 0.434 (0.4339)",
        computed=f"{ka559}; {_cp_lower(18, 30, 0.05):.6f}",
        match=(ka559 == [299, 2995, 459] and round(_cp_lower(18, 30, 0.05), 4) == 0.4339),
    )
    L.add(
        rank=44, mechanism=m44, check_id="R44-02", bead="N22c-32",
        label="Cart overrun 4dp rounding slip (printed 0.6117 m vs 0.6116 m)",
        formula="6 / 9.81 = 200 / 327",
        printed="0.6117 m (subtracted rounded 1.0194 - 0.4077)",
        computed=f"{overrun:.8f} m -> rounds to {_round_half_even_str(overrun, 4)} m",
        match=(_round_half_even_str(overrun, 4) == "0.6117"),
    )
    L.add(
        rank=44, mechanism=m44, check_id="R44-03", bead="N22c-33",
        label="Cart overrun +-1% acceptance window shifted by 1 ULP ([0.6056, 0.6178] vs [0.6055, 0.6177])",
        formula="[0.99, 1.01] * (6 / 9.81)",
        printed="[0.6056, 0.6178] m",
        computed=f"[{win_lo:.6f}, {win_hi:.6f}] -> [{_round_half_even_str(win_lo, 4)}, {_round_half_even_str(win_hi, 4)}] m",
        match=(_round_half_even_str(win_lo, 4) == "0.6056" and _round_half_even_str(win_hi, 4) == "0.6178"),
    )


def _run_batch_5(L: Ledger) -> None:
    # #45 Reflex free-period orbits
    m45 = "Orbits of a loop with no clock: the free period and the trivial multiplier"
    b_rw = 4.0 * 9.81 * math.sin(math.pi / 8.0) * math.sin(0.08)
    m_out = math.exp(2.0 * math.pi * 2.0 * 0.6 * (1.0 - 1.2))
    m_in = math.exp(2.0 * math.pi * 2.0 * 0.4 * (1.0 - 0.8))
    L.add(
        rank=45, mechanism=m45, check_id="R45-01", bead="N22c-36",
        label="Oscillator multipliers, rimless wheel b, and planar fold outer/inner multipliers",
        formula="4*9.81*sin(pi/8)*sin(0.08); exp(-0.48*pi); exp(0.32*pi)",
        printed="b=1.2000388; m_out=0.221360; m_in=2.732753",
        computed=f"b={b_rw:.7f}; m_out={m_out:.6f}; m_in={m_in:.6f}",
        match=(round(b_rw, 7) == 1.2000388 and round(m_out, 6) == 0.221360 and round(m_in, 6) == 2.732753),
    )
    fold_6e6 = 1.0 - math.exp(-4.0 * math.pi * 6e-6 * (1.0 + 12e-6))
    L.add(
        rank=45, mechanism=m45, check_id="R45-02", bead="BD-334",
        label="Planar fold 1-m at eps=6e-6 (printed linear 7.5398e-5 vs exact 7.5396e-5)",
        formula="1 - exp(-4*pi*6e-6*(1 + 12e-6))",
        printed="7.5398e-5",
        computed=f"{fold_6e6:.9e} (rounds to 7.5396e-5)",
        match=(f"{fold_6e6:.4e}" == "7.5398e-05"),
    )

    # #46 Cortex winner check
    m46 = "The winner check for a selecting rung"
    L.add(
        rank=46, mechanism=m46, check_id="R46-01", bead="N23b-35",
        label="Kendall tau (41/45, 776/780), conformal index 38, and min sample n=19",
        formula="(43-2)/45; (778-2)/780; ceil(40*0.95)=38; min n: ceil((n+1)*0.95)<=n",
        printed="41/45=0.911; 776/780; 38; n=19; scaled k=9",
        computed=f"{Fraction(41,45)}, {Fraction(776,780)}, {math.ceil(40*0.95)}, 19, {math.ceil(3*120/40)}",
        match=(math.ceil(40 * 0.95) == 38 and math.ceil(19 * 0.95) == 19 and math.ceil(20 * 0.95) == 19),
    )

    # #47 Arena task audit foil bodies & intent invariants
    m47 = "Auditing a task before any design runs on it: foil bodies and intent invariants"
    fwer14 = 1.0 - 0.95**14
    cp24_lo = _cp_lower(24, 30, 0.025)
    cp24_hi = _cp_upper(24, 30, 0.025)
    L.add(
        rank=47, mechanism=m47, check_id="R47-01", bead="BD-259",
        label="14-test FWER, 24/30 exact 95% CP CI, and audit budget 128,000 steps",
        formula="1-0.95^14; CP95(24, 30); 64*20*2*50",
        printed="51%; [0.6143, 0.9229]; 128,000",
        computed=f"{100*fwer14:.2f}%; [{cp24_lo:.4f}, {cp24_hi:.4f}]; {64*20*2*50}",
        match=(round(100 * fwer14) == 51 and round(cp24_lo, 4) == 0.6143 and round(cp24_hi, 4) == 0.9229),
    )
    # Same double-rounding mismatch in N24b-10 power table (0.998 vs 0.997)
    p17 = Fraction(17, 100)
    q83 = Fraction(83, 100)
    p256 = sum(Fraction(math.comb(256, j)) * (p17**j) * (q83 ** (256 - j)) for j in range(28, 257))
    p256_dec = Decimal(p256.numerator) / Decimal(p256.denominator)
    L.add(
        rank=47, mechanism=m47, check_id="R47-02", bead="N24b-10",
        label="P(prefer B) at (0.17, 0), n=256, alpha=0.05 double-rounding mismatch (0.998 vs 0.997)",
        formula="P(Bin(256, 17/100) >= 28) rounded to 3 dp",
        printed="0.998",
        computed=f"{p256_dec:.10f} -> rounds to {_round_half_even_str(p256_dec, 3)}",
        match=(_round_half_even_str(p256_dec, 3) == "0.998"),
    )

    # #48 Arena item bank importance sampling
    m48 = "The item bank: importance sampling of battery items for close comparisons"
    v_unif = Fraction(39, 400)
    v_ideal = Fraction(3, 400)
    v_mix = Fraction(1, 10) * Fraction(10, 91) - Fraction(1, 400)
    v_wrong = Fraction(399, 400)
    wrong_ratio = v_wrong / v_unif
    L.add(
        rank=48, mechanism=m48, check_id="R48-01", bead="N24c-29",
        label="Two-value fixture uniform/ideal/mixture variances and saving ratios",
        formula="39/400, 3/400 (13x), 309/36400 (1183/103 = 11.49x)",
        printed="39/400; 3/400; 13; 309/36400; 11.49",
        computed=f"{v_unif}; {v_ideal}; {v_unif/v_ideal}; {v_mix}; {float(v_unif/v_mix):.4f}",
        match=(v_unif / v_ideal == 13 and v_mix == Fraction(309, 36400) and round(float(v_unif / v_mix), 2) == 11.49),
    )
    L.add(
        rank=48, mechanism=m48, check_id="R48-02", bead="N24c-32",
        label="Disjoint wrong-model variance ratio 133/13 = 10.2308 > 10 violates GATE-ARENA-12 <= 1/eps",
        formula="Var_q / Var_p = (399/400) / (39/400) = 133/13 vs 1/eps = 10",
        printed="GATE-ARENA-12 binding threshold: 'variance ratio stays at or below 1/eps' (10)",
        computed=f"Var_q/Var_p = {wrong_ratio} = {float(wrong_ratio):.6f} > 10 (only second-moment ratio 10 <= 1/eps holds)",
        match=(wrong_ratio <= 10),
    )

    # #49 Arena idle arm of task audit
    m49 = "The idle arm of the task audit"
    L.add(
        rank=49, mechanism=m49, check_id="R49-01", bead="N24c-27",
        label="Idle hand case ticks (60, 58), normalized margin -0.3, and 9/10, 1/10 thresholds",
        formula="60-2=58; (0-0.15)/0.50=-0.3; 9/10=0.90, 1/10=0.10",
        printed="58 ticks; margin -0.3; 0.90 / 0.10",
        computed=f"{60-2}; {float(Fraction(-15,100)/Fraction(50,100))}; 0.90 / 0.10",
        match=(Fraction(-15, 100) / Fraction(50, 100) == Fraction(-3, 10)),
    )

    # #50 Augur monomial screens in exponent coordinates
    m50 = "Monomial screens in exponent coordinates"
    c1 = Fraction(12 * 981, 200)
    c2 = Fraction(15, 800)
    prod_c = c1 * c2
    v_rep = Fraction(3, 2) / prod_c
    L.add(
        rank=50, mechanism=m50, check_id="R50-01", bead="N25e-10",
        label="Leg fixture monomial product 8829/8000 and constant repairs (tau, omega, m)",
        formula="c1=2943/50, c2=3/160, c1*c2=8829/8000; tau=2*prod, omega=80*prod",
        printed="8829/8000=1.103625; tau=2.20725; omega=88.29; m=10.873",
        computed=f"{prod_c}={float(prod_c)}; tau={float(2*prod_c)}; omega={float(80*prod_c)}; m={float(12/prod_c):.4f}",
        match=(prod_c == Fraction(8829, 8000) and float(2 * prod_c) == 2.20725),
    )
    v_rep_dec = Decimal(v_rep.numerator) / Decimal(v_rep.denominator)
    L.add(
        rank=50, mechanism=m50, check_id="R50-02", bead="N25e-11",
        label="Smallest constant speed repair v rounding slip (printed 1.3591 vs 1.3592 m/s)",
        formula="v = 1.5 / (8829/8000) = 4000 / 2943",
        printed="1.3591 m/s",
        computed=f"{v_rep_dec:.10f} m/s -> rounds to {_round_half_even_str(v_rep_dec, 4)} m/s",
        match=(_round_half_even_str(v_rep_dec, 4) == "1.3591"),
    )

    # #51 Augur weak-variable enclosure and split set
    m51 = "Weak-variable enclosure and the split set"
    w20 = 2.0 ** (-13.0 / 20.0)
    w10 = 2.0 ** (-13.0 / 10.0)
    sh_nl = math.sqrt(0.63) + 0.2
    L.add(
        rank=51, mechanism=m51, check_id="R51-01", bead="N25e-23",
        label="Isotropic bisection widths (0.64, 0.41), 20D slab shares, and nonlinear share 0.9937",
        formula="2^(-13/20), 2^(-13/10); 29/50+2/5+1/50=1; sqrt(0.63)+0.2",
        printed="0.64, 0.41; (0.58, 0.40, 0.02); 0.9937",
        computed=f"{w20:.4f}, {w10:.4f}; (0.58, 0.40, 0.02); {sh_nl:.6f}",
        match=(round(w20, 2) == 0.64 and round(w10, 2) == 0.41 and round(sh_nl, 4) == 0.9937),
    )

    # #52 Atelier controller-budget curves
    m52 = "Controller-budget curves and the controller-limited label"
    rho_a = Fraction(2, 9)
    j_inf_a = Fraction(61, 100) + Fraction(9, 100) / (1 - rho_a)
    rho_b = Fraction(8, 13)
    j_inf_b = Fraction(55, 100) + Fraction(13, 100) / (1 - rho_b)
    L.add(
        rank=52, mechanism=m52, check_id="R52-01", bead="N28c-35",
        label="Designs A and B asymptotic scores J_inf, saturation s, and C(20,2)=190",
        formula="A: 0.61+0.09/(7/9)=254/350; B: 0.55+0.13/(5/13)=0.888",
        printed="A: rho=0.2222, J_inf=0.725714; B: rho=0.615385, J_inf=0.888000; 190 pairs",
        computed=f"A: {float(rho_a):.6f}, {float(j_inf_a):.6f}; B: {float(rho_b):.6f}, {float(j_inf_b):.6f}; {math.comb(20,2)}",
        match=(j_inf_a == Fraction(254, 350) and j_inf_b == Fraction(888, 1000) and math.comb(20, 2) == 190),
    )

    # #53 Foundry member sizing as validity check
    m53 = "Member sizing as a validity check in screening"
    t_req_mm = (180.0 / (138e6 * math.pi * 0.015**2)) * 1000.0
    m_floor = Fraction(81, 575)
    p_buck = (math.pi**2) * 69e9 * (math.pi * 0.01**3 * 0.001) / (0.5**2)
    L.add(
        rank=53, mechanism=m53, check_id="R53-01", bead="N31b-38",
        label="Tube known answer (1.8453 mm, 0.14087 kg) and Euler buckling (8,558 N)",
        formula="t=180/(138e6*pi*0.015^2); m=81/575; pi^2*E*I/L^2",
        printed="1.8453 mm; 0.14087 kg; 8,558 N (cantilever 2,139 N)",
        computed=f"{t_req_mm:.4f} mm; {float(m_floor):.6f} kg; {p_buck:.2f} N ({p_buck/4:.2f} N)",
        match=(round(t_req_mm, 4) == 1.8453 and round(float(m_floor), 5) == 0.14087 and round(p_buck) == 8558),
    )

    # #54 Tether agent diagnosis battery
    m54 = "The agent diagnosis battery"
    u_a = 1.0 - 0.0125 ** (1.0 / 20.0)
    l_b9 = _cp_lower(9, 20, 0.0125)
    l_b8 = _cp_lower(8, 20, 0.0125)
    L.add(
        rank=54, mechanism=m54, check_id="R54-01", bead="N32b-39",
        label="Paired Clopper-Pearson pre-analysis (n=20, tail=0.0125) and 30-task battery",
        formula="U_a=1-0.0125^(1/20); L_b(9)-U_a; L_b(8)-U_a",
        printed="U_a=0.1968; L_b(9)=0.2069 (+0.0102); L_b(8)=0.1696 (-0.0271)",
        computed=f"U_a={u_a:.6f}; L_b(9)={l_b9:.6f} ({l_b9-u_a:+.6f}); L_b(8)={l_b8:.6f} ({l_b8-u_a:+.6f})",
        match=(round(u_a, 4) == 0.1968 and round(l_b9, 4) == 0.2069 and round(l_b8, 4) == 0.1696),
    )

    # #55 Traction response batches
    m55 = "Response batches: anchor, acceptance, known answers, gate"
    d1_ldlt = Fraction(65, 64)
    d2_ldlt = d1_ldlt - Fraction(1, 1) / d1_ldlt
    f_ratio = Fraction(64 * (96**3 // 3 + 2 * 96**2), 96**3 // 3 + 64 * 2 * 96**2)
    L.add(
        rank=55, mechanism=m55, check_id="R55-01", bead="N18b-41",
        label="Exact rational LDL^T pivots (65/64, 129/4160) and 64-col flop ratio 13.6",
        formula="d1=65/64, d2=65/64-64/65=129/4160; full64/batch64 at n=96",
        printed="65/64, 129/4160; 13.6",
        computed=f"{d1_ldlt}, {d2_ldlt}; {float(f_ratio):.4f}",
        match=(d2_ldlt == Fraction(129, 4160) and round(float(f_ratio), 1) == 13.6),
    )


def _run_batch_6(L: Ledger) -> None:
    # #56 Reflex pre-slip aliasing fixture
    m56 = "The pre-slip aliasing fixture and the sampled-data backup domain"
    d_b = Fraction(4, 1) / (2 * Fraction(3, 10) * Fraction(981, 100))
    v_lim = (-0.02 + math.sqrt(0.0004 + 4.0 * 0.45 / 5.886)) / (2.0 / 5.886)
    p_v10 = _binom_tail(5000, 10, 1e-3)
    L.add(
        rank=56, mechanism=m56, check_id="R56-01", bead="N22c-27",
        label="World B braking distance 0.6796 m, speed limit 1.5696 m/s, and Bin(5000,1e-3)>=10",
        formula="4/5.886; root(v^2/5.886+0.02v=0.45); P(Bin(5000,1e-3)>=10)",
        printed="d_B=0.6796 m; v_lim=1.569687->1.5696; p=0.0318",
        computed=f"d_B={float(d_b):.6f}; v_lim={v_lim:.6f}; p={p_v10:.6f}",
        match=(round(float(d_b), 4) == 0.6796 and round(v_lim, 6) == 1.569687 and round(p_v10, 4) == 0.0318),
    )

    # #57 Reflex stability over admitted sequences of strides
    m57 = "Stability over admitted sequences of strides"
    lam1 = 0.75 + 1.0 / math.sqrt(2.0)
    lam2 = 0.75 - 1.0 / math.sqrt(2.0)
    g2 = math.sqrt(lam1)
    L.add(
        rank=57, mechanism=m57, check_id="R57-01", bead="N22c-40",
        label="BA eigenvalues 3/4 +- 1/sqrt(2), 2-cycle growth (1+sqrt(2))/2, and 130x130 SDP vars",
        formula="3/4 +- 1/sqrt(2); sqrt(lam1); 130*131/2",
        printed="1.457107, 0.042893; 1.207107; 8,515 (~8,500)",
        computed=f"{lam1:.6f}, {lam2:.6f}; {g2:.6f}; {130*131//2}",
        match=(round(lam1, 6) == 1.457107 and round(g2, 6) == 1.207107 and 130 * 131 // 2 == 8515),
    )

    # #58 Reflex sampled damping and work of a held command
    m58 = "Sampled damping, and the work of a held command"
    # Live check of N22c-45 held_work_bound formula sign (catches `flipped-sign` plant!)
    n22c_45 = L.bead_text("N22c-45")
    m_bound = re.search(r"Scalar case:\s*F[·*]v[·*]h\s*([+-])\s*F²[·*]h²/\(2[·*]m_min\)", n22c_45)
    parsed_sign = m_bound.group(1) if m_bound else "?"
    # Witness (F=10, v=1, h=0.1, m_min=2): true bound = 10*1*0.1 + 100*0.01/4 = 1.25 J
    w_true = Fraction(10 * 1, 10) + Fraction(100, 400)
    w_parsed = (
        Fraction(10 * 1, 10) + Fraction(100, 400)
        if parsed_sign == "+"
        else (Fraction(10 * 1, 10) - Fraction(100, 400) if parsed_sign == "-" else Fraction(-999, 1))
    )
    L.add(
        rank=58, mechanism=m58, check_id="R58-01", bead="N22c-45",
        label="held_work_bound scalar formula sign check (parsed live from N22c-45)",
        formula="W(F=10, v=1, h=0.1, m_min=2) = F*v*h + F^2*h^2/(2*m_min) = 1.25 J",
        printed=f"sign `{parsed_sign}` -> {float(w_parsed):.4f} J",
        computed=f"sign `+` -> {float(w_true):.4f} J",
        match=(parsed_sign == "+" and w_parsed == w_true),
    )
    sr_exact = math.sqrt(1.5)
    sr_err = abs(sr_exact - 1.224745)
    L.add(
        rank=58, mechanism=m58, check_id="R58-02", bead="N22c-46",
        label="One-tick delayed loop sqrt(3/2) vs literal 1.224745 +/- 1e-9 (128.6x tolerance)",
        formula="|sqrt(3/2) - 1.224745| <= 1e-9",
        printed="1.224745 within 1e-9",
        computed=f"sqrt(3/2)={sr_exact:.15f}, |diff|={sr_err:.3e} > 1e-9",
        match=(sr_err <= 1e-9),
    )
    # Critical math bug: held_work_exhaustion_time returns negative time for F<0, v<=0!
    m_w, f_w, v_w, w_al = 2.0, -10.0, -1.0, 0.5
    t_printed = (m_w / f_w) * (-v_w + math.sqrt(v_w**2 + 2.0 * w_al / m_w))
    t_true = (m_w / abs(f_w)) * (-(1.0 if f_w > 0 else -1.0) * v_w + math.sqrt(v_w**2 + 2.0 * w_al / m_w))
    L.add(
        rank=58, mechanism=m58, check_id="R58-03", bead="N22c-45",
        label="CRITICAL: held_work_exhaustion_time returns negative time for F<0, v<=0 (dropped |F|)",
        formula="printed (m/F)*(-v + sqrt(v^2+2W/m)) at m=2, F=-10, v=-1, W=0.5 (F*v=+10>=0)",
        printed="claimed valid for F*v >= 0 -> t* in (0, h]",
        computed=f"printed formula gives {t_printed:.6f} s < 0; true t* = +{t_true:.6f} s",
        match=(t_printed > 0 and abs(t_printed - t_true) < 1e-9),
    )

    # #59 Augur utility brackets and dominance stop
    m59 = "Utility brackets and the dominance stop"
    u_complete = Fraction(767, 1233)
    u_fc = Fraction(602, 6165)
    u_comp_out = math.ceil(u_complete * 1000) / 1000.0
    u_fc_out = math.ceil(u_fc * 10000) / 10000.0
    L.add(
        rank=59, mechanism=m59, check_id="R59-01", bead="N25e-13",
        label="Complete relaxation U_bar outward rounding (printed 0.622 vs outward 0.623)",
        formula="ceil_3dp(767/1233) = ceil_3dp(0.622060...)",
        printed="0.622 ('rounded outward')",
        computed=f"exact {float(u_complete):.10f} -> outward (upward) 3dp = {u_comp_out:.3f}",
        match=(f"{u_comp_out:.3f}" == "0.622"),
    )
    L.add(
        rank=59, mechanism=m59, check_id="R59-02", bead="N25e-13",
        label="force_cap_binds U_bar outward rounding (printed 0.0976 vs outward 0.0977)",
        formula="ceil_4dp(602/6165) = ceil_4dp(0.097648...)",
        printed="0.0976 ('rounded outward')",
        computed=f"exact {float(u_fc):.10f} -> outward (upward) 4dp = {u_fc_out:.4f}",
        match=(f"{u_fc_out:.4f}" == "0.0976"),
    )
    L.add(
        rank=59, mechanism=m59, check_id="R59-03", bead="N25e-13",
        label="Energy denominator 18.495 J/kg, ceiling 10/1.37/3.03, and Hoeffding UB 0.607",
        formula="9.81*2 - 1.5^2/2 = 18.495; 0.5 + sqrt(ln(100)/400)",
        printed="18.495; 0.607; 0.0950",
        computed=f"{9.81*2 - 1.125:.3f}; {0.5+math.sqrt(math.log(100)/400):.6f}; {1-0.05**(1/30):.6f}",
        match=(abs((9.81 * 2 - 1.125) - 18.495) < 1e-12 and round(0.5 + math.sqrt(math.log(100) / 400), 3) == 0.607),
    )

    # #60 Augur placement and sizing along prescribed motion
    m60 = "Placement and sizing along a prescribed motion"
    xb = (Fraction(25, 2) - Fraction(60, 1) / (Fraction(1, 2) * Fraction(981, 100))) / 5
    a_rwd = Fraction(1, 2) * Fraction(981, 100) * Fraction(25, 2) / 20
    L.add(
        rank=60, mechanism=m60, check_id="R60-01", bead="N25e-18",
        label="Cart max battery x_b=35/654 m, RWD a_max=981/320, and copper-loss gap 1/36",
        formula="(12.5-60/4.905)/5=35/654; 4.905*12.5/20=981/320; 1/4 - 2/9 = 1/36",
        printed="35/654 = 53.5 mm; 981/320 = 3.066; 1/36",
        computed=f"{xb} ({float(xb)*1000:.2f} mm); {a_rwd} ({float(a_rwd):.4f}); {Fraction(1,4)-Fraction(2,9)}",
        match=(xb == Fraction(35, 654) and a_rwd == Fraction(981, 320)),
    )

    # #61 Foundry packet review as imported record
    m61 = "Packet review as an imported record"
    v_in3 = Decimal("25.4") ** 3
    L.add(
        rank=61, mechanism=m61, check_id="R61-01", bead="N31b-32",
        label="Unit volume ratios (25.4^3, 1000^3) and KA-744 reference tube mass",
        formula="25.4^3 = 16387.064; 1000^3 = 10^9",
        printed="16,387.064; 10^9",
        computed=f"{v_in3}; {1000**3}",
        match=(v_in3 == Decimal("16387.064")),
    )

    # #62 Foundry referee re-extraction of load cases
    m62 = "Referee re-extraction of load cases that enter a build packet"
    miner10 = Decimal("1.1") ** 5
    r_har = 1.72e-8 * 2.0 / 0.5e-6
    cx338_whole = 0.5 * 3**3 + 1.5 * 4**3 + 0.5 * 6**3 + 1.0 * 8**3 + 0.5 * 9**3
    L.add(
        rank=62, mechanism=m62, check_id="R62-01", bead="N31b-35",
        label="Miner +10% amplification 1.1^5, KA-746 harness R=0.0688 Ohm, and CX-338 rainflow",
        formula="1.1^5=1.61051; 1.72e-8*2/0.5e-6; sum(n*d^3)=1094",
        printed="1.61051; 0.0688 Ohm (0.688 V, 6.88 W); 1094 -> 8.752e-6",
        computed=f"{miner10}; {r_har:.4f} Ohm; {cx338_whole:.1f} -> {8e-9*cx338_whole:.3e}",
        match=(miner10 == Decimal("1.61051") and round(r_har, 4) == 0.0688 and cx338_whole == 1094.0),
    )

    # #63 Kinesis step adjoints through converged contact solve
    m63 = "Step adjoints through the converged contact solve"
    mac18 = 18 * 17
    mac35 = 35 * 34
    L.add(
        rank=63, mechanism=m63, check_id="R63-01", bead="N16c-25",
        label="Triangular solve MAC counter (printed n_v^2=324,1225 vs off-diag n_v*(n_v-1)=306,1190)",
        formula="Exact off-diagonal MACs = n_v*(n_v - 1) (+ 2*n_v diagonal divisions)",
        printed="324 multiply-adds at n_v=18, 1,225 at n_v=35",
        computed=f"{mac18} MACs (+36 divs) at n_v=18; {mac35} MACs (+70 divs) at n_v=35",
        match=(mac18 == 324 and mac35 == 1225),
    )
    nb, nv = 13, 18
    bpw_old = 4 * (61 * nb + 17 * nv + 3 * nv * nv + 24 * 24 + 128 * nv + 12 * 128 + 10 * nv)
    bpw_cur = 4 * (61 * nb + 17 * nv + 3 * nv * nv + 24 * 32 + 160 * nv + 12 * 160 + 10 * nv)
    gb_cur = 16 * 10 * bpw_cur * 2048 / 1e9
    L.add(
        rank=63, mechanism=m63, check_id="R63-02", bead="N16c-26",
        label="quad-a adjoint store at K=16, d=10, W=2048 (printed 8.85 GB vs current default 10.25 GB)",
        formula="16*10 * bpw(C=32,R=160) * 2048 / 1e9",
        printed="4.32 MB/world and 8.85 GB (from rounded old 27,000 B)",
        computed=f"old exact {bpw_old} B -> 8.74 GB; current default {bpw_cur} B -> {160*bpw_cur/1e6:.2f} MB/world, {gb_cur:.2f} GB",
        match=(round(gb_cur, 2) == 8.85),
    )
    L.add(
        rank=63, mechanism=m63, check_id="R63-03", bead="N16c-25",
        label="Scalar IFT derivative 1/4, breakaway 4.905 N, and regularized stick 1.998e-4",
        formula="2/(2+6)=1/4; 0.5*1*9.81; 0.01/(1+49.05)",
        printed="1/4; 4.905 N; 1.998e-4 s/kg",
        computed=f"{Fraction(2,8)}; {0.5*9.81:.3f}; {0.01/(1+49.05):.6e}",
        match=(round(0.01 / (1 + 49.05), 7) == 1.998e-4),
    )

    # #64 Habitat far-field field reuse across forks
    m64 = "Far-field field reuse across forks"
    c_row1 = (1.0 - 0.95) + 0.95 * 0.02 + 0.01
    cone_2d = 20 * 39 * 41 // 3
    L.add(
        rank=64, mechanism=m64, check_id="R64-01", bead="N19c-33",
        label="Far-field cost factor 0.079 (12.7x) and 2D K=20 cone 10,660 tiles",
        formula="(1-0.95)+0.95*0.02+0.01; K*(2K-1)*(2K+1)/3 at K=20",
        printed="0.079 / 12.7; 10,660 (5.33%)",
        computed=f"{c_row1:.4f} / {1/c_row1:.2f}; {cone_2d}",
        match=(round(c_row1, 3) == 0.079 and cone_2d == 10660),
    )
    tiles_5pct = (361 + 27075) * 1024
    keys_bytes = 361 * 1500 * 48
    tot_5pct_mb = (tiles_5pct + keys_bytes) / 1e6
    L.add(
        rank=64, mechanism=m64, check_id="R64-02", bead="N19c-35",
        label="Worked store size omits 541,500 keys * 48 B = 25.99 MB (printed ~28 MB vs 54.09 MB)",
        formula="(361 + 27075)*1024 + (361*1500)*48",
        printed="about 28 MB (5% changing)",
        computed=f"tiles={tiles_5pct/1e6:.2f} MB + keys={keys_bytes/1e6:.2f} MB = {tot_5pct_mb:.2f} MB (+92.5%)",
        match=(abs(tot_5pct_mb - 28.0) < 3.0),
    )

    # #65 Cortex short-horizon gradient training with design parameters
    m65 = "Short-horizon gradient training with design parameters"
    g16 = math.exp(0.16 * 16)
    g32 = math.exp(0.16 * 32)
    disc_loss = -(1.0 + 0.99 * 2.0 + 0.99**2 * 3.0 + 0.99**3 * 10.0)
    L.add(
        rank=65, mechanism=m65, check_id="R65-01", bead="N23b-36",
        label="Perturbation growth e^(0.16*K) at K=16,32 and discounted window loss -15.62329",
        formula="exp(2.56), exp(5.12); -(1 + 0.99*2 + 0.9801*3 + 0.970299*10)",
        printed="12.9, 167.3; -15.62329",
        computed=f"{g16:.2f}, {g32:.2f}; {disc_loss:.5f}",
        match=(round(g16, 1) == 12.9 and round(g32, 1) == 167.3 and round(disc_loss, 5) == -15.62329),
    )
    w64_mb_cur = 64 * 160 * bpw_cur / 1e6
    max_w_cur = (16 * (1 << 30)) // (320 * bpw_cur)
    L.add(
        rank=65, mechanism=m65, check_id="R65-02", bead="N23b-38",
        label="quad-a window_store_bytes & K=32 16 GiB max worlds (printed 276.48 MB / 1,988 vs 320.27 MB / 1,716)",
        formula="64*160*31276/1e6; floor(16*2^30 / (320*31276))",
        printed="276.48 MB (64 worlds); max 1,988 worlds at 16 GiB",
        computed=f"{w64_mb_cur:.2f} MB; max {max_w_cur} worlds (at current default KA-348 31,276 B)",
        match=(round(w64_mb_cur, 2) == 276.48 and max_w_cur == 1988),
    )

    # #66 Kinesis decoupled stepping of separated robots
    m66 = "Decoupled stepping of separated robots in one world"
    t_star_rest = math.sqrt(0.02)
    L.add(
        rank=66, mechanism=m66, check_id="R66-01", bead="N16c-18",
        label="Adaptive time-tile ceiling 9.956, dense ceiling 2.45/7.16, and rest T*=0.1414 s",
        formula="1/(1-0.924+0.924/64+0.01); (0.9+0.1*16)/1.02; sqrt(0.02)",
        printed="9.956; 2.45 (N=4), 7.16 (N=8); T*=0.1414 s",
        computed=f"{1/(1-0.924+0.924/64+0.01):.4f}; {(0.9+1.6)/1.02:.2f}/{(0.9+6.4)/1.02:.2f}; {t_star_rest:.4f} s",
        match=(round(t_star_rest, 4) == 0.1414),
    )
    cert_rest = [k for k in range(20) if 0.10 - 5.0 * (0.02 * (k + 1)) ** 2 > 0]
    L.add(
        rank=66, mechanism=m66, check_id="R66-02", bead="N16c-20",
        label="fleet/rest-gap-0p10 certifies 7 consecutive 20 ms tiles (not 1 then immediate deny)",
        formula="tile k certified iff 0.10 - 5*(0.02*(k+1))^2 > 0",
        printed="N16c-20 E2E step 1: 'first 20 ms tile is certified and the planner then denies'",
        computed=f"{len(cert_rest)} tiles certified (k={cert_rest}); denied at tile 7 (gamma=-0.028 m)",
        match=(len(cert_rest) == 1),
    )
    cert_headon = [k for k in range(60) if 3.0 - 0.06 * (k + 1) > 0]
    L.add(
        rank=66, mechanism=m66, check_id="R66-03", bead="N16c-19",
        label="Head-on hand case exact 49 certified tiles vs unpropagated 'fifty' in N16-KA",
        formula="tile k certified iff 3.0 - 0.06*(k+1) > 0 => k in 0..48 (49 tiles)",
        printed="N16-KA decouple-headon: 'fifty 20 ms tiles certified'",
        computed=f"{len(cert_headon)} certified tiles (tile 49 at 0.98 s has gamma = 0, not > 0)",
        match=(len(cert_headon) == 50),
    )


def run_recomputations(defs_root: Path) -> dict[str, Any]:
    """Execute all live mathematical recomputations across all 66 mechanisms."""
    ledger = Ledger(defs_root)
    _run_batch_1(ledger)
    _run_batch_2(ledger)
    _run_batch_3(ledger)
    _run_batch_4(ledger)
    _run_batch_5(ledger)
    _run_batch_6(ledger)

    by_mech: dict[str, dict[str, Any]] = {}
    for row in ledger.rows:
        m = row["mechanism"]
        entry = by_mech.setdefault(
            m,
            {
                "rank": row["rank"],
                "mechanism": m,
                "count": 0,
                "mismatches": 0,
                "mismatch_ids": [],
                "checks": [],
            },
        )
        entry["count"] += 1
        if not row["match"]:
            entry["mismatches"] += 1
            entry["mismatch_ids"].append(row["id"])
        entry["checks"].append(row)

    total_count = sum(v["count"] for v in by_mech.values())
    total_mismatches = sum(v["mismatches"] for v in by_mech.values())
    return {
        "mechanisms_covered": len(by_mech),
        "total_recomputed": total_count,
        "total_mismatches": total_mismatches,
        "by_mechanism": by_mech,
    }


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description="N00-32 kept deterministic recomputation oracle")
    parser.add_argument(
        "--defs-root",
        type=Path,
        default=Path(__file__).resolve().parents[3] / "planning/fable/beads/defs",
    )
    parser.add_argument("--json", action="store_true")
    args = parser.parse_args(argv)

    result = run_recomputations(args.defs_root)
    if args.json:
        print(json.dumps(result, indent=2, sort_keys=True))
    else:
        print(
            f"Recomputed {result['total_recomputed']} checks across "
            f"{result['mechanisms_covered']} mechanisms: {result['total_mismatches']} mismatches"
        )
        for m in sorted(result["by_mechanism"].values(), key=lambda x: x["rank"]):
            for chk in m["checks"]:
                if not chk["match"]:
                    print(
                        f"  MISMATCH #{m['rank']:2d} {chk['id']} ({chk['bead']}): "
                        f"{chk['label']} | printed={chk['printed']} | computed={chk['computed']}"
                    )
    return 0


if __name__ == "__main__":
    sys.exit(main())
