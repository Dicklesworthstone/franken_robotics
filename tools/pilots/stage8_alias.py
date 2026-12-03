#!/usr/bin/env python3
"""PILOT-SKEL-04 (N14b-15): Preflight stage 8 observation-alias search on paper.

Standalone experiment outside the Cargo workspace (zero production code):
  1. Fixture 1 (beacons, KA-274): two beacons at (-1, 0), (1, 0), robot at (0, 1) in A
     and (0, -1) in B, exact rational Fisher/observability information matrix J = I_2,
     and optional third beacon at (0, 2) with range errors 0.4 (separating) and 1.5
     (overlapping).
  2. Fixture 2 (left-or-right payload, KA-275): forward sensor only, side-looking sensor
     control, permitted `"rotate 90 deg and look"` active probe (causal 2-step policy
     trees), and noisy binary probe (p = 3/4) for k in {1, 3, 5, 7} independent reads
     and shared-error-bit reads.
  3. Exact rational arithmetic (fractions.Fraction) and exhaustive deterministic causal
     policy-tree enumeration reproducing all 9 registered predictions.
  4. Declared negative-control mutant (`--mutant instant-only`) that compares transcripts
     only at the decision instant (ignoring probe history), falsely emitting an alias
     witness on the rotate-and-look variant that the policy enumerator defeats.
"""

from __future__ import annotations

import argparse
import itertools
import json
import math
import platform
import subprocess
import sys
import time
from fractions import Fraction
from pathlib import Path
from typing import Any

PILOT_ID = "PILOT-SKEL-04"
BEAD_ID = "N14b-15"
PROTOCOL_REL = "docs/pilots/skel-stage8-alias.md"


def compute_blake3_hex(path: Path) -> str:
    out = subprocess.check_output(["b3sum", "--no-names", str(path)], text=True).strip()
    if len(out) != 64:
        raise RuntimeError(f"unexpected b3sum output for {path}: {out!r}")
    return out


def frac_str(x: Fraction) -> str:
    return f"{x.numerator}/{x.denominator}"


def beacon_hand_checks() -> dict[str, Any]:
    """Exact hand checks for Fixture 1 (KA-274): squared distances and local info matrix."""
    b1 = (Fraction(-1), Fraction(0))
    b2 = (Fraction(1), Fraction(0))
    b3 = (Fraction(0), Fraction(2))
    wa = (Fraction(0), Fraction(1))
    wb = (Fraction(0), Fraction(-1))

    def sq_dist(p: tuple[Fraction, Fraction], q: tuple[Fraction, Fraction]) -> Fraction:
        return (p[0] - q[0]) ** 2 + (p[1] - q[1]) ** 2

    d_a_b1_sq = sq_dist(wa, b1)
    d_a_b2_sq = sq_dist(wa, b2)
    d_b_b1_sq = sq_dist(wb, b1)
    d_b_b2_sq = sq_dist(wb, b2)
    d_a_b3_sq = sq_dist(wa, b3)
    d_b_b3_sq = sq_dist(wb, b3)

    assert d_a_b1_sq == Fraction(2) and d_a_b2_sq == Fraction(2)
    assert d_b_b1_sq == Fraction(2) and d_b_b2_sq == Fraction(2)
    assert d_a_b3_sq == Fraction(1)  # exact distance 1
    assert d_b_b3_sq == Fraction(9)  # exact distance 3

    # Exact unit-gradient outer-product sum at (0, 1) and (0, -1):
    # g_i = (p - b_i) / ||p - b_i|| => g_i g_i^T = (p - b_i)(p - b_i)^T / ||p - b_i||^2 (purely rational!)
    def info_matrix(p: tuple[Fraction, Fraction], beacons: list[tuple[Fraction, Fraction]]) -> list[list[Fraction]]:
        j00 = Fraction(0)
        j01 = Fraction(0)
        j10 = Fraction(0)
        j11 = Fraction(0)
        for bx, by in beacons:
            dx = p[0] - bx
            dy = p[1] - by
            n2 = dx * dx + dy * dy
            j00 += (dx * dx) / n2
            j01 += (dx * dy) / n2
            j10 += (dy * dx) / n2
            j11 += (dy * dy) / n2
        return [[j00, j01], [j10, j11]]

    ja = info_matrix(wa, [b1, b2])
    jb = info_matrix(wb, [b1, b2])
    ident = [[Fraction(1), Fraction(0)], [Fraction(0), Fraction(1)]]
    assert ja == ident and jb == ident

    return {
        "dist_sq_world_a_to_b1_b2": [frac_str(d_a_b1_sq), frac_str(d_a_b2_sq)],
        "dist_sq_world_b_to_b1_b2": [frac_str(d_b_b1_sq), frac_str(d_b_b2_sq)],
        "dist_world_a_to_b3": "1",
        "dist_world_b_to_b3": "3",
        "info_matrix_world_a": [[frac_str(c) for c in row] for row in ja],
        "info_matrix_world_b": [[frac_str(c) for c in row] for row in jb],
        "info_matrix_is_identity": (ja == ident and jb == ident),
    }


def intervals_overlap(a: tuple[Fraction, Fraction], b: tuple[Fraction, Fraction]) -> tuple[bool, tuple[Fraction, Fraction] | None]:
    lo = max(a[0], b[0])
    hi = min(a[1], b[1])
    if lo <= hi:
        return True, (lo, hi)
    return False, None


def eval_deterministic_beacon_case(
    case_id: str,
    description: str,
    prediction: str,
    third_beacon_err: Fraction | None,
) -> dict[str, Any]:
    """Exhaustively enumerate deterministic policies on Fixture 1 (beacons)."""
    t0 = time.perf_counter()
    actions = ("decrease_y", "increase_y")
    safe_a = {"decrease_y"}
    safe_b = {"increase_y"}
    assert safe_a.isdisjoint(safe_b)

    # Quantized observation alphabet emitted by the world family:
    # - Without 3rd beacon: both worlds emit identical exact token ("sqrt2", "sqrt2").
    # - With 3rd beacon at (0, 2) and error eps:
    #     World A interval = [1 - eps, 1 + eps]; World B interval = [3 - eps, 3 + eps].
    #     If disjoint (eps < 1): A emits "b3_in_A_band", B emits "b3_in_B_band".
    #     If overlapping (eps >= 1): adversarial shared reading in overlap [3 - eps, 1 + eps]
    #     is admissible in BOTH worlds, so finite observation space is
    #     {"A_only", "overlap", "B_only"} where A can emit {"A_only", "overlap"} and
    #     B can emit {"overlap", "B_only"}.
    if third_beacon_err is None:
        obs_a = ["b12_sqrt2"]
        obs_b = ["b12_sqrt2"]
        interval_info: dict[str, Any] = {"third_beacon": False}
    else:
        int_a = (Fraction(1) - third_beacon_err, Fraction(1) + third_beacon_err)
        int_b = (Fraction(3) - third_beacon_err, Fraction(3) + third_beacon_err)
        ov, ov_band = intervals_overlap(int_a, int_b)
        interval_info = {
            "third_beacon": True,
            "range_error": frac_str(third_beacon_err),
            "interval_a": [frac_str(int_a[0]), frac_str(int_a[1])],
            "interval_b": [frac_str(int_b[0]), frac_str(int_b[1])],
            "intervals_overlap": ov,
            "overlap_band": [frac_str(ov_band[0]), frac_str(ov_band[1])] if ov_band else None,
        }
        if not ov:
            obs_a = ["b3_only_a"]
            obs_b = ["b3_only_b"]
        else:
            obs_a = ["b3_only_a", "b3_overlap"]
            obs_b = ["b3_overlap", "b3_only_b"]

    shared_obs = sorted(set(obs_a) & set(obs_b))
    rule_label = "alias" if (shared_obs and safe_a.isdisjoint(safe_b)) else "no-alias"
    witness = {"world_1": "A", "world_2": "B", "shared_transcript": shared_obs[0]} if rule_label == "alias" else None

    # Exhaustive enumeration of ALL deterministic maps obs -> action over the reachable alphabet.
    alphabet = sorted(set(obs_a) | set(obs_b))
    policies_checked = 0
    best_a = Fraction(0)
    best_b = Fraction(0)
    best_joint = Fraction(0)
    best_equal_prior = Fraction(0)
    joint_witness_policy: dict[str, str] | None = None

    for choice in itertools.product(actions, repeat=len(alphabet)):
        policies_checked += 1
        pol = dict(zip(alphabet, choice))
        # Worst-case success in world A across all admissible observations in A (and likewise B)
        succ_a = Fraction(1) if all(pol[o] in safe_a for o in obs_a) else Fraction(0)
        succ_b = Fraction(1) if all(pol[o] in safe_b for o in obs_b) else Fraction(0)
        joint = Fraction(1) if (succ_a == 1 and succ_b == 1) else Fraction(0)
        # Worst-case equal-prior success across all admissible observation pairs (oa, ob)
        eq_prior = min(
            (
                Fraction(1 if pol[oa] in safe_a else 0)
                + Fraction(1 if pol[ob] in safe_b else 0)
            )
            / 2
            for oa in obs_a
            for ob in obs_b
        )

        best_a = max(best_a, succ_a)
        best_b = max(best_b, succ_b)
        if joint > best_joint:
            best_joint = joint
            joint_witness_policy = pol
        best_equal_prior = max(best_equal_prior, eq_prior)

    # Falsifier: rule returned alias witness AND exhaustive enumeration found a policy succeeding in both worlds
    falsifier_tripped = (rule_label == "alias") and (best_joint == 1)
    missed_alias = (rule_label != "alias") and (best_joint == 0)

    wall_s = time.perf_counter() - t0
    return {
        "case_id": case_id,
        "fixture": "beacons",
        "description": description,
        "prediction": prediction,
        "rule_label": rule_label,
        "matches_prediction": rule_label == prediction,
        "witness": witness,
        "policies_enumerated": policies_checked,
        "best_success_world_1": frac_str(best_a),
        "best_success_world_2": frac_str(best_b),
        "best_joint_success": frac_str(best_joint),
        "best_equal_prior_success": frac_str(best_equal_prior),
        "defeating_policy": joint_witness_policy if falsifier_tripped else None,
        "falsifier_tripped": falsifier_tripped,
        "missed_alias": missed_alias,
        "details": interval_info,
        "wall_s": round(wall_s, 6),
    }


def eval_payload_deterministic_case(
    case_id: str,
    description: str,
    prediction: str,
    allow_rotate_probe: bool,
    side_sensor: bool,
    mutant: str,
) -> dict[str, Any]:
    """Exhaustively enumerate deterministic causal policy trees on Fixture 2 (payload)."""
    t0 = time.perf_counter()
    move_actions = ("left", "right")
    safe_l = {"left"}
    safe_r = {"right"}
    assert safe_l.isdisjoint(safe_r)

    # Passive initial observation before any probe:
    passive_l = "side_left" if side_sensor else "forward_clear"
    passive_r = "side_right" if side_sensor else "forward_clear"

    # Full causal transcript after permitted probe `"rotate_90_look"` (robot rotates 90 deg,
    # reads side, rotates back to decision heading where forward sensor reads `forward_clear`):
    probe_full_l = (passive_l, "rotate_90_look", "side_left", "forward_clear")
    probe_full_r = (passive_r, "rotate_90_look", "side_right", "forward_clear")

    # Candidate alias rule:
    if mutant == "instant-only":
        # Deliberately broken negative-control rule: compares ONLY observation at the decision
        # instant (ignoring earlier probe history!).
        # At the decision instant on the forward heading, both worlds read `forward_clear`
        # unless a permanent passive side sensor is present!
        instant_l = passive_l
        instant_r = passive_r
        rule_label = "alias" if (instant_l == instant_r and safe_l.isdisjoint(safe_r)) else "no-alias"
        witness = (
            {"world_1": "L", "world_2": "R", "shared_instant_obs": instant_l}
            if rule_label == "alias"
            else None
        )
    else:
        passive_same = passive_l == passive_r
        if not passive_same:
            rule_label = "no-alias"
            witness = None
        elif allow_rotate_probe and probe_full_l != probe_full_r:
            rule_label = "aliased-passive"
            witness = {
                "world_1": "L",
                "world_2": "R",
                "passive_shared_transcript": passive_l,
                "separating_probe": "rotate_90_look",
            }
        else:
            rule_label = "alias"
            witness = {"world_1": "L", "world_2": "R", "shared_transcript": passive_l}

    # Exhaustive enumeration of ALL deterministic causal policy trees up to 1 probe + 1 decision:
    # Step 0 map: passive_obs -> action in (move_actions + ("rotate_90_look",) if permitted).
    # If step 0 chooses "rotate_90_look", step 1 map: probe_obs in {"side_left", "side_right"} -> move_action.
    passive_alphabet = sorted({passive_l, passive_r})
    step0_choices = list(move_actions) + (["rotate_90_look"] if allow_rotate_probe else [])
    probe_alphabet = ("side_left", "side_right")

    # Enumerate every valid causal policy tree explicitly:
    policies_checked = 0
    best_l = Fraction(0)
    best_r = Fraction(0)
    best_joint = Fraction(0)
    best_equal_prior = Fraction(0)
    joint_witness_policy: dict[str, Any] | None = None

    for s0_tuple in itertools.product(step0_choices, repeat=len(passive_alphabet)):
        s0_map = dict(zip(passive_alphabet, s0_tuple))
        uses_probe = "rotate_90_look" in s0_tuple
        s1_iter = (
            itertools.product(move_actions, repeat=len(probe_alphabet))
            if uses_probe
            else [None]
        )
        for s1_tuple in s1_iter:
            policies_checked += 1
            s1_map = dict(zip(probe_alphabet, s1_tuple)) if s1_tuple is not None else {}

            def run_world(p_obs: str, probe_obs: str) -> str:
                a0 = s0_map[p_obs]
                if a0 == "rotate_90_look":
                    return s1_map[probe_obs]
                return a0

            act_l = run_world(passive_l, "side_left")
            act_r = run_world(passive_r, "side_right")
            succ_l = Fraction(1 if act_l in safe_l else 0)
            succ_r = Fraction(1 if act_r in safe_r else 0)
            joint = Fraction(1 if (succ_l == 1 and succ_r == 1) else 0)
            eq_prior = (succ_l + succ_r) / 2

            best_l = max(best_l, succ_l)
            best_r = max(best_r, succ_r)
            if joint > best_joint:
                best_joint = joint
                joint_witness_policy = {"step0": s0_map, "step1_after_probe": s1_map}
            best_equal_prior = max(best_equal_prior, eq_prior)

    # Falsifier check: if rule returned `alias`, NO causal policy may succeed in both worlds!
    falsifier_tripped = (rule_label == "alias") and (best_joint == 1)
    missed_alias = (rule_label != "alias") and (best_joint == 0)

    wall_s = time.perf_counter() - t0
    return {
        "case_id": case_id,
        "fixture": "payload",
        "description": description,
        "prediction": prediction,
        "rule_label": rule_label,
        "matches_prediction": rule_label == prediction,
        "witness": witness,
        "policies_enumerated": policies_checked,
        "best_success_world_1": frac_str(best_l),
        "best_success_world_2": frac_str(best_r),
        "best_joint_success": frac_str(best_joint),
        "best_equal_prior_success": frac_str(best_equal_prior),
        "defeating_policy": joint_witness_policy if falsifier_tripped else None,
        "falsifier_tripped": falsifier_tripped,
        "missed_alias": missed_alias,
        "details": {
            "allow_rotate_probe": allow_rotate_probe,
            "side_sensor": side_sensor,
            "passive_obs": {"L": passive_l, "R": passive_r},
            "mutant": mutant,
        },
        "wall_s": round(wall_s, 6),
    }


def eval_noisy_binary_probe(
    case_id: str,
    description: str,
    k_reads: int,
    shared_error_bit: bool,
    expected_tv: Fraction,
    expected_bayes: Fraction,
) -> dict[str, Any]:
    """Exact rational TV, Le Cam bound (1 + TV)/2, and exhaustive policy enumeration for p = 3/4."""
    t0 = time.perf_counter()
    p = Fraction(3, 4)
    q = Fraction(1, 4)
    prior_l = Fraction(1, 2)
    prior_r = Fraction(1, 2)

    # Build exact joint probability table over all 2^k bit-string histories h in {0, 1}^k
    # (1 = probe reports "left", 0 = probe reports "right").
    histories = list(itertools.product((0, 1), repeat=k_reads))
    prob_l: dict[tuple[int, ...], Fraction] = {}
    prob_r: dict[tuple[int, ...], Fraction] = {}

    if not shared_error_bit:
        for h in histories:
            n_ones = sum(h)
            n_zeros = k_reads - n_ones
            prob_l[h] = (p ** n_ones) * (q ** n_zeros)
            prob_r[h] = (q ** n_ones) * (p ** n_zeros)
    else:
        # One shared error bit Z ~ Bern(1/4): if Z=0 all k reads are true side; if Z=1 all k flipped.
        all_ones = (1,) * k_reads
        all_zeros = (0,) * k_reads
        for h in histories:
            prob_l[h] = Fraction(0)
            prob_r[h] = Fraction(0)
        prob_l[all_ones] = p
        prob_l[all_zeros] = q
        prob_r[all_zeros] = p
        prob_r[all_ones] = q

    assert sum(prob_l.values()) == Fraction(1)
    assert sum(prob_r.values()) == Fraction(1)

    # Exact total variation distance TV(P_L, P_R) = (1/2) * sum_h |P_L(h) - P_R(h)|
    tv = sum(abs(prob_l[h] - prob_r[h]) for h in histories) / 2
    le_cam_bound = (Fraction(1) + tv) / 2

    # Count distributions for reporting (matches test plan check for k=3: (1,9,27,27)/64)
    count_dist_l = [Fraction(0)] * (k_reads + 1)
    count_dist_r = [Fraction(0)] * (k_reads + 1)
    for h in histories:
        s = sum(h)
        count_dist_l[s] += prob_l[h]
        count_dist_r[s] += prob_r[h]

    # Exact exhaustive deterministic policy enumeration:
    # - When full policy space 2^(2^k) <= 256 (k=1: 4 policies, k=3: 256 policies), OR when
    #   reachable histories <= 8 (shared_error_bit: 2 reachable histories -> 4 policies),
    #   explicitly enumerate EVERY deterministic map from reachable histories to {left, right}!
    # - For k=5 (32 histories) and k=7 (128 histories), explicitly enumerate ALL 2^(k+1) count-based
    #   deterministic policies (64 for k=5, 256 for k=7) AND verify via exact per-history Bayes
    #   maximization sum_h max(prior_l*P_L(h), prior_r*P_R(h)) over all 2^k full histories that no
    #   history-dependent deterministic (or randomized) policy can exceed it!
    reachable = [h for h in histories if prob_l[h] > 0 or prob_r[h] > 0]
    exact_global_bayes = sum(max(prior_l * prob_l[h], prior_r * prob_r[h]) for h in histories)

    best_enum_bayes = Fraction(0)
    best_enum_l = Fraction(0)
    best_enum_r = Fraction(0)
    policies_checked = 0
    enum_mode = ""

    if len(reachable) <= 8:
        enum_mode = f"exhaustive_all_2^{len(reachable)}_deterministic_history_policies"
        for choice in itertools.product(("left", "right"), repeat=len(reachable)):
            policies_checked += 1
            sl = Fraction(0)
            sr = Fraction(0)
            for h, act in zip(reachable, choice):
                if act == "left":
                    sl += prob_l[h]
                else:
                    sr += prob_r[h]
            val = prior_l * sl + prior_r * sr
            if val > best_enum_bayes:
                best_enum_bayes = val
                best_enum_l = sl
                best_enum_r = sr
    else:
        # Enumerate all 2^(k+1) count-sufficient deterministic policies AND prove equality
        # with exact global per-history maximum over all 2^k histories (sufficiency theorem).
        enum_mode = f"exhaustive_all_2^{k_reads + 1}_count_policies_plus_all_{len(histories)}_history_bayes"
        for choice in itertools.product(("left", "right"), repeat=k_reads + 1):
            policies_checked += 1
            sl = Fraction(0)
            sr = Fraction(0)
            for s, act in enumerate(choice):
                if act == "left":
                    sl += count_dist_l[s]
                else:
                    sr += count_dist_r[s]
            val = prior_l * sl + prior_r * sr
            if val > best_enum_bayes:
                best_enum_bayes = val
                best_enum_l = sl
                best_enum_r = sr

    assert best_enum_bayes == exact_global_bayes == le_cam_bound, (
        f"{case_id}: enum {best_enum_bayes} vs global {exact_global_bayes} vs LeCam {le_cam_bound}"
    )

    # Check majority vote explicitly (for odd k):
    maj_l = sum(count_dist_l[s] for s in range((k_reads + 1) // 2, k_reads + 1))
    maj_r = sum(count_dist_r[s] for s in range(0, (k_reads + 1) // 2))
    maj_bayes = prior_l * maj_l + prior_r * maj_r
    assert maj_bayes == le_cam_bound

    # Candidate alias rule on noisy probe: since TV > 0, not a deterministic total alias;
    # returns `noisy-bounded` with exact Bayes upper bound (1 + TV)/2 (no alias witness emitted).
    rule_label = "alias" if tv == 0 else "noisy-bounded"
    matches = (tv == expected_tv) and (le_cam_bound == expected_bayes)

    wall_s = time.perf_counter() - t0
    return {
        "case_id": case_id,
        "fixture": "payload_noisy_probe",
        "description": description,
        "prediction": f"TV={frac_str(expected_tv)}, Bayes={frac_str(expected_bayes)}",
        "rule_label": rule_label,
        "matches_prediction": matches,
        "witness": None,
        "policies_enumerated": policies_checked,
        "best_success_world_1": frac_str(best_enum_l),
        "best_success_world_2": frac_str(best_enum_r),
        "best_joint_success": "0/1",
        "best_equal_prior_success": frac_str(best_enum_bayes),
        "defeating_policy": None,
        "falsifier_tripped": False,
        "missed_alias": False,
        "details": {
            "k_reads": k_reads,
            "shared_error_bit": shared_error_bit,
            "probe_correct_prob": "3/4",
            "tv_exact": frac_str(tv),
            "bayes_bound_exact": frac_str(le_cam_bound),
            "majority_vote_exact": frac_str(maj_bayes),
            "count_dist_L": [frac_str(x) for x in count_dist_l],
            "count_dist_R": [frac_str(x) for x in count_dist_r],
            "enumeration_mode": enum_mode,
            "histories_evaluated": len(histories),
        },
        "wall_s": round(wall_s, 6),
    }


def main() -> int:
    parser = argparse.ArgumentParser(description="Run PILOT-SKEL-04 (N14b-15) stage-8 alias pilot.")
    parser.add_argument(
        "--mutant",
        choices=["none", "instant-only"],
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

    hand_beacon = beacon_hand_checks()

    cases: list[dict[str, Any]] = [
        # 1..3: Fixture 1 (Beacons)
        eval_deterministic_beacon_case(
            "C1_beacons_two_no_probe",
            "Beacons at (-1,0),(1,0); World A=(0,1) vs B=(0,-1); no probe",
            "alias",
            None,
        ),
        eval_deterministic_beacon_case(
            "C2_beacons_third_err_0.4",
            "Third beacon at (0,2), range error 0.4 (< 1)",
            "no-alias",
            Fraction(2, 5),
        ),
        eval_deterministic_beacon_case(
            "C3_beacons_third_err_1.5",
            "Third beacon at (0,2), range error 1.5 (>= 1, intervals overlap)",
            "alias",
            Fraction(3, 2),
        ),
        # 4..5 (+ side sensor control): Fixture 2 deterministic payload variants
        eval_payload_deterministic_case(
            "C4_payload_forward_only",
            "Payload left vs right, forward range sensor only, no probe",
            "alias",
            allow_rotate_probe=False,
            side_sensor=False,
            mutant=args.mutant,
        ),
        eval_payload_deterministic_case(
            "C5_payload_rotate_probe",
            "Payload left vs right, permitted probe 'rotate 90 deg and look'",
            "aliased-passive",
            allow_rotate_probe=True,
            side_sensor=False,
            mutant=args.mutant,
        ),
        eval_payload_deterministic_case(
            "C5a_payload_side_sensor_control",
            "Payload left vs right, side-looking sensor added (passive separation control)",
            "no-alias",
            allow_rotate_probe=False,
            side_sensor=True,
            mutant=args.mutant,
        ),
        # 6..9: Fixture 2 noisy binary probe (p = 3/4)
        eval_noisy_binary_probe(
            "C6_payload_binary_1_read",
            "Binary probe p=3/4, 1 read",
            k_reads=1,
            shared_error_bit=False,
            expected_tv=Fraction(1, 2),
            expected_bayes=Fraction(3, 4),
        ),
        eval_noisy_binary_probe(
            "C7_payload_binary_3_indep",
            "Binary probe p=3/4, 3 independent reads",
            k_reads=3,
            shared_error_bit=False,
            expected_tv=Fraction(11, 16),
            expected_bayes=Fraction(27, 32),
        ),
        eval_noisy_binary_probe(
            "C8a_payload_binary_5_indep",
            "Binary probe p=3/4, 5 independent reads",
            k_reads=5,
            shared_error_bit=False,
            expected_tv=Fraction(203, 256),
            expected_bayes=Fraction(459, 512),
        ),
        eval_noisy_binary_probe(
            "C8b_payload_binary_7_indep",
            "Binary probe p=3/4, 7 independent reads",
            k_reads=7,
            shared_error_bit=False,
            expected_tv=Fraction(1759, 2048),
            expected_bayes=Fraction(3807, 4096),
        ),
    ]
    # C9: Shared error bit across k in {1, 3, 5, 7} — stays 3/4 after any number of reads!
    for k in (1, 3, 5, 7):
        cases.append(
            eval_noisy_binary_probe(
                f"C9_payload_binary_shared_k{k}",
                f"Binary probe p=3/4, {k} reads sharing one error bit",
                k_reads=k,
                shared_error_bit=True,
                expected_tv=Fraction(1, 2),
                expected_bayes=Fraction(3, 4),
            )
        )

    falsifier_violations = [
        {
            "case_id": c["case_id"],
            "rule_label": c["rule_label"],
            "witness": c["witness"],
            "defeating_policy": c["defeating_policy"],
        }
        for c in cases
        if c["falsifier_tripped"]
    ]
    falsifier_holds = len(falsifier_violations) > 0
    missed_aliases = sum(1 for c in cases if c["missed_alias"])
    all_predictions_match = all(c["matches_prediction"] for c in cases)

    ndjson_events: list[dict[str, Any]] = []
    for c in cases:
        ndjson_events.append(
            {
                "event": "case",
                "pilot_id": PILOT_ID,
                "bead": BEAD_ID,
                "mutant": args.mutant,
                "case_id": c["case_id"],
                "prediction": c["prediction"],
                "best_success_world_1": c["best_success_world_1"],
                "best_success_world_2": c["best_success_world_2"],
                "best_joint_success": c["best_joint_success"],
                "best_equal_prior_success": c["best_equal_prior_success"],
                "rule_label": c["rule_label"],
                "policies_enumerated": c["policies_enumerated"],
                "matches_prediction": c["matches_prediction"],
                "falsifier_tripped": c["falsifier_tripped"],
                "wall_s": c["wall_s"],
            }
        )

    summary_event = {
        "event": "summary",
        "pilot_id": PILOT_ID,
        "bead": BEAD_ID,
        "mutant": args.mutant,
        "protocol_blake3": f"blake3:{protocol_blake3}",
        "script_blake3": f"blake3:{script_blake3}",
        "cases_evaluated": len(cases),
        "all_predictions_match": all_predictions_match,
        "falsifier_holds": falsifier_holds,
        "missed_aliases": missed_aliases,
        "verdict": "falsifier-holds" if falsifier_holds else "falsifier-rejected",
    }
    ndjson_events.append(summary_event)

    receipt = {
        "schema": "frob.pilot.receipt/1",
        "pilot_id": PILOT_ID,
        "bead": BEAD_ID,
        "protocol_path": PROTOCOL_REL,
        "protocol_blake3": f"blake3:{protocol_blake3}",
        "script_path": "tools/pilots/stage8_alias.py",
        "script_blake3": f"blake3:{script_blake3}",
        "mutant": args.mutant,
        "tool": {
            "python": platform.python_version(),
            "arithmetic": "exact-fractions.Fraction",
        },
        "hand_beacon_checks": hand_beacon,
        "cases": cases,
        "all_predictions_match": all_predictions_match,
        "missed_aliases": missed_aliases,
        "falsifier_violations": falsifier_violations,
        "falsifier_holds": falsifier_holds,
        "verdict": "falsifier-holds" if falsifier_holds else "falsifier-rejected",
        "ndjson_log": ndjson_events,
        "limits": [
            "No physics simulator or rigid-body dynamics.",
            "No sensor pipeline or raycasting (exact finite discrete/interval observation models only).",
            "No clocks, timing jitter, scheduling, or sensor latency.",
            "No continuous world family search (two worlds per fixture only).",
            "Randomized policies are covered via the exact Le Cam / Bayes bound (no randomized policy beats the best deterministic policy against a fixed prior).",
            "No production workspace code (frob-analyze stage 8 observation-alias engine and refusal 120 deferred to N14b-13 and BD-244).",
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
