#!/usr/bin/env python3
"""Exact and double-precision arithmetic recomputations for N00-31 (18 unaudited MOR claims).

Every arithmetic check in N00-31 is computed here from first principles using exact
rational arithmetic (`fractions.Fraction`) alongside IEEE-754 binary64 projections so
every number in `planning/fable/mor/MOR_CLAIMS_AUDIT_ROUND_2.jsonl` reproduces
deterministically from a clean checkout with zero third-party dependencies.
"""

from __future__ import annotations

import argparse
import json
import math
from fractions import Fraction
from typing import Any

# Committed SHA-256 of the immutable first-round audit file
# `planning/fable/mor/MOR_CLAIMS_AUDITED.jsonl` (94 lines, 468,758 bytes).
ROUND1_COMMITTED_SHA256 = (
    "edfcc08de5f871c536d23c2ac8812591afadf5e0584c970979db026b41906630"
)
ROUND1_LINE_COUNT = 94
ROUND2_CLAIM_COUNT = 18

EXPECTED_ROUND2_IDS: tuple[str, ...] = (
    "C035",
    "C040",
    "C045",
    "C046",
    "C047",
    "C049",
    "C050",
    "C051",
    "C053",
    "C054",
    "C055",
    "C060",
    "C061",
    "C087",
    "C088",
    "C089",
    "C090",
    "C094",
)


def _frac_record(value: Fraction) -> dict[str, Any]:
    return {
        "exact": f"{value.numerator}/{value.denominator}"
        if value.denominator != 1
        else str(value.numerator),
        "float": float(value),
    }


def compute_c040_quadruped_cap(
    total_s: Fraction = Fraction(354),
    non_training_s: Fraction = Fraction(54),
    uncorrected_total_s: Fraction = Fraction(474),
    uncorrected_non_training_s: Fraction = Fraction(174),
) -> dict[str, Any]:
    """C040: Amdahl ceiling for removing training+compilation on quadruped-class briefs.

    Composite quadruped iteration from C006 / N00-18:
    - Corrected (JIT inside the 5 min Playground run): 5.9 min = 354 s total,
      non-training residual 0.3 + 0.5 + 0.1 = 0.9 min = 54 s, training = 300 s (84.75%).
      Ceiling = 354 / 54 = 59 / 9 = 6.5555... (~6.56x, rounded 6.6x).
    - Uncorrected (compile double-counted as separate 2 min): 7.9 min = 474 s total,
      removing 5 min training alone leaves 2.9 min = 174 s -> 474 / 174 = 79 / 29 (~2.72x);
      removing training + compile leaves 54 s -> 474 / 54 = 79 / 9 (~8.78x).
    In all three cases the ceiling is strictly below 10x on quadruped-class briefs.
    """
    if total_s <= 0 or non_training_s <= 0 or non_training_s > total_s:
        raise ValueError("total_s and non_training_s must satisfy 0 < non_training_s <= total_s")
    if uncorrected_total_s <= 0 or uncorrected_non_training_s <= 0:
        raise ValueError("uncorrected totals must be positive")

    training_s = total_s - non_training_s
    training_share = training_s / total_s
    cap_corrected = total_s / non_training_s
    cap_uncorrected_training_only = uncorrected_total_s / uncorrected_non_training_s
    cap_uncorrected_train_and_compile = uncorrected_total_s / non_training_s
    return {
        "total_s": _frac_record(total_s),
        "training_s": _frac_record(training_s),
        "non_training_s": _frac_record(non_training_s),
        "training_share": _frac_record(training_share),
        "quadruped_cap": _frac_record(cap_corrected),
        "quadruped_cap_2dp": round(float(cap_corrected), 2),
        "quadruped_cap_1dp": round(float(cap_corrected), 1),
        "uncorrected_training_only_cap": _frac_record(cap_uncorrected_training_only),
        "uncorrected_train_and_compile_cap": _frac_record(cap_uncorrected_train_and_compile),
        "reaches_10x_alone": cap_corrected >= Fraction(10),
    }


def compute_c045_world_steps(
    worlds: int = 4096,
    horizon_s: Fraction = Fraction(10),
    dt_s: Fraction = Fraction(2, 1000),
    decimation: int = 10,
    gpu_quad_steps_per_s: Fraction = Fraction(2_000_000),
    gpu_hum_steps_per_s: Fraction = Fraction(500_000),
    referee_cores: int = 24,
    referee_rt_per_core: Fraction = Fraction(1, 5),
) -> dict[str, Any]:
    """C045: Full-battery world-steps, control steps, and wall-clock by tier.

    4,096 worlds * (10 s / 2 ms) = 20,480,000 = 2.048e7 world-steps
    (2,048,000 = 2.048e6 control steps at decimation 10 — catching P03's 10x unit slip).
    """
    if worlds <= 0 or horizon_s <= 0 or dt_s <= 0 or decimation <= 0:
        raise ValueError("worlds, horizon_s, dt_s, and decimation must be positive")
    steps_per_world = horizon_s / dt_s
    world_steps = Fraction(worlds) * steps_per_world
    control_steps = world_steps / Fraction(decimation)
    world_seconds = Fraction(worlds) * horizon_s
    gpu_quad_s = world_steps / gpu_quad_steps_per_s
    gpu_hum_s = world_steps / gpu_hum_steps_per_s
    referee_ws_per_s = Fraction(referee_cores) * referee_rt_per_core
    referee_s = world_seconds / referee_ws_per_s
    return {
        "worlds": worlds,
        "steps_per_world": _frac_record(steps_per_world),
        "world_steps": _frac_record(world_steps),
        "control_steps": _frac_record(control_steps),
        "world_seconds": _frac_record(world_seconds),
        "gpu_quad_wall_s": _frac_record(gpu_quad_s),
        "gpu_hum_wall_s": _frac_record(gpu_hum_s),
        "referee_24core_0p2x_wall_s": _frac_record(referee_s),
    }


def compute_c050_sampling_cost(
    policy_hz: int = 50,
    sim_dt_s: Fraction = Fraction(2, 1000),
    episode_s: int = 20,
) -> dict[str, Any]:
    """C050: Sampling-based predictive control cost vs policy rollout."""
    policy_steps_per_sim_s = Fraction(1) / sim_dt_s
    # Lowest published sample count (arXiv:2511.19204): 30 samples, 3 iterations, 0.9 s at 2 ms.
    low_horizon_steps = int(Fraction(9, 10) / sim_dt_s)
    low_steps_per_tick = 30 * 3 * low_horizon_steps
    low_steps_per_sim_s = Fraction(low_steps_per_tick * policy_hz)
    low_ratio_vs_policy = low_steps_per_sim_s / policy_steps_per_sim_s
    low_steps_per_episode = low_steps_per_tick * policy_hz * episode_s
    # DIAL-MPC quadruped trot (2,048 * 16 * 2) and humanoid jog (2,048 * 25 * 4) at 20 ms planning step.
    quad_trot_steps_per_tick = 2048 * 16 * 2
    hum_jog_steps_per_tick = 2048 * 25 * 4
    return {
        "policy_steps_per_sim_s": _frac_record(policy_steps_per_sim_s),
        "lowest_published_steps_per_tick": low_steps_per_tick,
        "lowest_published_steps_per_episode_20s": low_steps_per_episode,
        "lowest_published_ratio_vs_policy": _frac_record(low_ratio_vs_policy),
        "dial_quad_trot_steps_per_tick": quad_trot_steps_per_tick,
        "dial_hum_jog_steps_per_tick": hum_jog_steps_per_tick,
    }


def compute_c053_scene_bytes(
    volume_m3: Fraction = Fraction(300),
    spacing_m: Fraction = Fraction(2, 100),
    bytes_per_sample: int = 2,
    worlds: int = 8192,
) -> dict[str, Any]:
    """C053: Dense 16-bit home distance field bytes and 8,192-world total.

    Exact decimal SI units (matching the plan and P04):
    2 bytes * 300 m^3 / (0.02 m)^3 = 75,000,000 bytes = 75 MB;
    75,000,000 * 8,192 = 614,400,000,000 bytes = 614.4 GB (printed 614 GB).
    """
    if volume_m3 <= 0 or spacing_m <= 0 or bytes_per_sample <= 0 or worlds <= 0:
        raise ValueError("volume_m3, spacing_m, bytes_per_sample, and worlds must be positive")
    samples = volume_m3 / (spacing_m**3)
    scene_bytes = Fraction(bytes_per_sample) * samples
    total_bytes = scene_bytes * Fraction(worlds)
    scene_mb = scene_bytes / Fraction(1_000_000)
    total_gb = total_bytes / Fraction(1_000_000_000)
    return {
        "bytes_per_sample": bytes_per_sample,
        "samples": _frac_record(samples),
        "scene_bytes": _frac_record(scene_bytes),
        "scene_mb": _frac_record(scene_mb),
        "total_bytes": _frac_record(total_bytes),
        "total_gb": _frac_record(total_gb),
        "total_gb_rounded_int": round(float(total_gb)),
    }


def compute_c054_scene_table(bytes_per_sample: int = 2) -> dict[str, Any]:
    """C054: Dense and narrow-band 16-bit scene memory table and device capacities.

    Volumes: home 300 m^3, warehouse 60*40*8 = 19,200 m^3, six-storey building 57,600 m^3.
    Surface areas: 1,000 / 35,000 / 65,000 m^2.
    Narrow-band occupancy: min(1, (A / V) * t * s) for t in [8, 20] voxels.
    """
    if bytes_per_sample <= 0:
        raise ValueError("bytes_per_sample must be positive")
    scenes = {
        "home": {"volume_m3": Fraction(300), "area_m2": Fraction(1_000)},
        "warehouse": {"volume_m3": Fraction(60 * 40 * 8), "area_m2": Fraction(35_000)},
        "building": {"volume_m3": Fraction(57_600), "area_m2": Fraction(65_000)},
    }
    spacings = {
        "1cm": Fraction(1, 100),
        "2cm": Fraction(2, 100),
        "4cm": Fraction(4, 100),
    }
    table: dict[str, Any] = {}
    for name, dims in scenes.items():
        vol = dims["volume_m3"]
        area = dims["area_m2"]
        row: dict[str, Any] = {}
        for sp_label, sp in spacings.items():
            dense_bytes = Fraction(bytes_per_sample) * vol / (sp**3)
            dense_gb = dense_bytes / Fraction(1_000_000_000)
            dense_mb = dense_bytes / Fraction(1_000_000)
            occ_lo = min(Fraction(1), (area / vol) * Fraction(8) * sp)
            occ_hi = min(Fraction(1), (area / vol) * Fraction(20) * sp)
            band_lo_gb = dense_gb * occ_lo
            band_hi_gb = dense_gb * occ_hi
            # §19.4 adds 128 B of 2-bit region labels per 1,024 B brick (+12.5% = 9/8).
            band_labels_lo_gb = band_lo_gb * Fraction(9, 8)
            band_labels_hi_gb = band_hi_gb * Fraction(9, 8)
            gain_lo = Fraction(1) / occ_hi
            gain_hi = Fraction(1) / occ_lo
            row[sp_label] = {
                "dense_bytes": _frac_record(dense_bytes),
                "dense_mb": _frac_record(dense_mb),
                "dense_gb": _frac_record(dense_gb),
                "band_occ_lo": _frac_record(occ_lo),
                "band_occ_hi": _frac_record(occ_hi),
                "band_lo_gb": _frac_record(band_lo_gb),
                "band_hi_gb": _frac_record(band_hi_gb),
                "band_with_labels_lo_gb": _frac_record(band_labels_lo_gb),
                "band_with_labels_hi_gb": _frac_record(band_labels_hi_gb),
                "sparsity_gain_lo": _frac_record(gain_lo),
                "sparsity_gain_hi": _frac_record(gain_hi),
            }
        table[name] = row

    # RTX 4090 dense scene budgets: 12 GB to 16 GB.
    budget_lo = Fraction(12_000_000_000)
    budget_hi = Fraction(16_000_000_000)
    home_2cm = Fraction(int(table["home"]["2cm"]["dense_bytes"]["exact"]))
    wh_2cm = Fraction(int(table["warehouse"]["2cm"]["dense_bytes"]["exact"]))
    wh_1cm = Fraction(int(table["warehouse"]["1cm"]["dense_bytes"]["exact"]))
    wh_1cm_band_hi_gb = Fraction(
        table["warehouse"]["1cm"]["band_hi_gb"]["exact"]
    )
    wh_1cm_band_labels_hi_gb = Fraction(
        table["warehouse"]["1cm"]["band_with_labels_hi_gb"]["exact"]
    )

    capacities_4090_dense = {
        "home_2cm": [math.floor(budget_lo / home_2cm), math.floor(budget_hi / home_2cm)],
        "warehouse_2cm": [math.floor(budget_lo / wh_2cm), math.floor(budget_hi / wh_2cm)],
        "warehouse_1cm": [math.floor(budget_lo / wh_1cm), math.floor(budget_hi / wh_1cm)],
    }

    return {
        "scenes": table,
        "capacities_4090_dense": capacities_4090_dense,
        "warehouse_1cm_narrow_band_fits_16gb_4090": wh_1cm_band_hi_gb <= Fraction(16),
        "warehouse_1cm_narrow_band_with_labels_fits_16gb_4090": (
            wh_1cm_band_labels_hi_gb <= Fraction(16)
        ),
    }


def compute_c055_resolution_and_force(
    span_m: Fraction = Fraction(20),
    bits: int = 16,
    stiffness_n_per_m: Fraction = Fraction(100_000),
    truncated_half_range_m: Fraction = Fraction(8, 100),
) -> dict[str, Any]:
    """C055: 16-bit distance-field resolution and contact-force quantum.

    Untruncated +-10 m (20 m span):
      20 m / 65,536 = 0.00030517578125 m (~0.305 mm);
      * 10^5 N/m = 30.517578125 N (~30.5 N).
    Plan §19.4 truncated +-8 cm (0.16 m span, 65,535 intervals):
      0.16 m / 65,535 = 2.44144e-6 m (~2.44 um); half-step ripple ~0.122 N.
    """
    if span_m <= 0 or bits <= 0 or stiffness_n_per_m <= 0 or truncated_half_range_m <= 0:
        raise ValueError("all inputs must be positive")
    levels = 1 << bits
    quantum_m = span_m / Fraction(levels)
    quantum_mm = quantum_m * Fraction(1000)
    force_quantum_n = quantum_m * stiffness_n_per_m

    trunc_span_m = Fraction(2) * truncated_half_range_m
    trunc_step_m = trunc_span_m / Fraction(levels - 1)
    trunc_step_um = trunc_step_m * Fraction(1_000_000)
    trunc_half_step_force_n = (trunc_step_m / Fraction(2)) * stiffness_n_per_m
    return {
        "levels": levels,
        "quantum_m": _frac_record(quantum_m),
        "quantum_mm": _frac_record(quantum_mm),
        "quantum_mm_3dp": round(float(quantum_mm), 3),
        "force_quantum_n": _frac_record(force_quantum_n),
        "force_quantum_n_1dp": round(float(force_quantum_n), 1),
        "truncated_step_um": _frac_record(trunc_step_um),
        "truncated_half_step_force_n": _frac_record(trunc_half_step_force_n),
    }


def compute_c060_kappa_times_u(
    u_exact: Fraction = Fraction(1, 1 << 24),
    u_rounded: Fraction = Fraction(6, 100_000_000),
) -> dict[str, Any]:
    """C060: kappa_2(H) * u for binary32 unit round-off u = 2^-24 (~5.96e-8) and 6.0e-8.

    Recomputed from C061's table:
    - Near-rigid raw [2e6, 3e6]: exact [0.1192, 0.1788]; at 6.0e-8 -> [0.12, 0.18].
      (C060 printed 0.14-0.19 raw; discrepancy recorded, never silently adopted.)
    - Near-rigid scaled [2e5, 5e5]: exact [0.0119, 0.0298]; at 6.0e-8 -> [0.012, 0.030].
    - Default raw [3e4, 1e5]: exact [0.00179, 0.00596].
    - Default scaled [2e3, 9e3]: exact [0.000119, 0.000536].
    """
    ranges = {
        "near_rigid_raw": (Fraction(2_000_000), Fraction(3_000_000)),
        "near_rigid_scaled": (Fraction(200_000), Fraction(500_000)),
        "default_raw": (Fraction(30_000), Fraction(100_000)),
        "default_scaled": (Fraction(2_000), Fraction(9_000)),
    }
    out: dict[str, Any] = {
        "u_single_exact": _frac_record(u_exact),
        "u_single_rounded": _frac_record(u_rounded),
        "printed_near_rigid_raw": [0.14, 0.19],
    }
    for key, (lo, hi) in ranges.items():
        out[key] = {
            "kappa_lo": int(lo),
            "kappa_hi": int(hi),
            "exact_lo": _frac_record(lo * u_exact),
            "exact_hi": _frac_record(hi * u_exact),
            "rounded_u_lo": _frac_record(lo * u_rounded),
            "rounded_u_hi": _frac_record(hi * u_rounded),
        }
    out["raw_matches_printed_0p14_0p19"] = False
    return out


def compute_c087_step_cost_us(
    quad_steps_per_s: Fraction = Fraction(2_000_000),
    hum_steps_per_s: Fraction = Fraction(500_000),
    incumbent_g1_flat_steps_per_s: Fraction = Fraction(2_550_000),
    incumbent_g1_hf_steps_per_s: Fraction = Fraction(1_680_000),
) -> dict[str, Any]:
    """C087: Microseconds per world-step at plan targets and incumbent benchmark."""
    us = Fraction(1_000_000)
    return {
        "quad_target_us": _frac_record(us / quad_steps_per_s),
        "hum_target_us": _frac_record(us / hum_steps_per_s),
        "incumbent_g1_flat_us": _frac_record(us / incumbent_g1_flat_steps_per_s),
        "incumbent_g1_heightfield_us": _frac_record(us / incumbent_g1_hf_steps_per_s),
    }


def compute_c089_overall_gain(
    arith_share: Fraction = Fraction(2, 10),
    arith_speedup: Fraction = Fraction(3, 2),
) -> dict[str, Any]:
    """C089: Amdahl overall gain for speeding arithmetic stages by 1.5x at 10-20% share.

    1 / (0.8 + 0.2 / 1.5) = 15 / 14 = 1.07142857... (~1.071, strictly < 1.1).
    """
    if not (Fraction(0) < arith_share < Fraction(1)) or arith_speedup <= 0:
        raise ValueError("arith_share must lie in (0, 1) and arith_speedup must be positive")
    gain = Fraction(1) / ((Fraction(1) - arith_share) + arith_share / arith_speedup)
    low_share = Fraction(1, 10)
    gain_low_share = Fraction(1) / ((Fraction(1) - low_share) + low_share / arith_speedup)
    ceiling_inf = Fraction(1) / (Fraction(1) - arith_share)
    return {
        "arith_share": _frac_record(arith_share),
        "arith_speedup": _frac_record(arith_speedup),
        "overall_gain": _frac_record(gain),
        "overall_gain_3dp": round(float(gain), 3),
        "overall_gain_at_10pct": _frac_record(gain_low_share),
        "ceiling_infinite_arith_speedup": _frac_record(ceiling_inf),
        "strictly_below_1p1": gain < Fraction(11, 10),
    }


def compute_all() -> dict[str, Any]:
    """Recompute every arithmetic check in N00-31."""
    return {
        "C040": compute_c040_quadruped_cap(),
        "C045": compute_c045_world_steps(),
        "C050": compute_c050_sampling_cost(),
        "C053": compute_c053_scene_bytes(),
        "C054": compute_c054_scene_table(),
        "C055": compute_c055_resolution_and_force(),
        "C060": compute_c060_kappa_times_u(),
        "C087": compute_c087_step_cost_us(),
        "C089": compute_c089_overall_gain(),
    }


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--json", action="store_true", help="Emit canonical JSON summary.")
    args = parser.parse_args()
    results = compute_all()
    if args.json:
        print(json.dumps(results, indent=2, sort_keys=True))
    else:
        print(f"C040 quadruped Amdahl cap: {results['C040']['quadruped_cap']['exact']} = {results['C040']['quadruped_cap_2dp']}x")
        print(f"C045 world-steps: {results['C045']['world_steps']['exact']} (control steps: {results['C045']['control_steps']['exact']})")
        print(f"C053 home 2cm: {results['C053']['scene_mb']['exact']} MB; 8,192 worlds: {results['C053']['total_gb']['float']} GB")
        print(
            f"C054 warehouse dense: 2cm={results['C054']['scenes']['warehouse']['2cm']['dense_gb']['float']} GB, "
            f"1cm={results['C054']['scenes']['warehouse']['1cm']['dense_gb']['float']} GB"
        )
        print(
            f"C055 +-10m 16-bit: {results['C055']['quantum_mm_3dp']} mm, {results['C055']['force_quantum_n_1dp']} N"
        )
        print(
            f"C060 kappa*u (u=2^-24): raw={results['C060']['near_rigid_raw']['exact_lo']['float']:.4f}.."
            f"{results['C060']['near_rigid_raw']['exact_hi']['float']:.4f}, "
            f"scaled={results['C060']['near_rigid_scaled']['exact_lo']['float']:.4f}.."
            f"{results['C060']['near_rigid_scaled']['exact_hi']['float']:.4f}"
        )
        print(f"C087 step cost: quad={results['C087']['quad_target_us']['float']} us, hum={results['C087']['hum_target_us']['float']} us")
        print(f"C089 overall gain: {results['C089']['overall_gain']['exact']} = {results['C089']['overall_gain_3dp']}x")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
