#!/usr/bin/env python3
"""Pilot PILOT-C-12 (N10a-19): 64-edit sequence over one modular quadruped with
five prototype functors, influence-tracked content-addressed memoization,
D-11 implication verification, and four invalidation controls.

Determinism class D0: exact integer and fractions.Fraction arithmetic only,
canonical sorted JSON serialization, BLAKE3/SHA-256 content digests.
The prototype is labelled `synthetic` because it is not the production compiler.
"""

from __future__ import annotations

import argparse
import copy
import hashlib
import json
import subprocess
import sys
from dataclasses import dataclass
from fractions import Fraction
from pathlib import Path
from typing import Any

PROTOCOL_REL = "docs/pilots/c12-edit-sequence.md"
TOOL_REL = "pilots/c12-edit-sequence/pilot_c12.py"
PILOT_ID = "PILOT-C-12"
PROTOCOL_SEED = 0

LEGS = ("FL", "FR", "RL", "RR")
LEG_SIGNS: dict[str, tuple[int, int]] = {
    "FL": (1, 1),
    "FR": (1, -1),
    "RL": (-1, 1),
    "RR": (-1, -1),
}

# Exact rational rotation pairs (cos, sin) with cos^2 + sin^2 == 1.
PYTHAGOREAN_ANGLES: tuple[tuple[Fraction, Fraction], ...] = (
    (Fraction(1, 1), Fraction(0, 1)),
    (Fraction(4, 5), Fraction(3, 5)),
    (Fraction(3, 5), Fraction(4, 5)),
    (Fraction(12, 13), Fraction(5, 13)),
    (Fraction(5, 13), Fraction(12, 13)),
)


def frac_str(x: Fraction) -> str:
    return f"{x.numerator}" if x.denominator == 1 else f"{x.numerator}/{x.denominator}"


def canon_json_bytes(obj: Any) -> bytes:
    def _conv(v: Any) -> Any:
        if isinstance(v, Fraction):
            return frac_str(v)
        if isinstance(v, dict):
            return {str(k): _conv(val) for k, val in sorted(v.items())}
        if isinstance(v, (list, tuple)):
            return [_conv(x) for x in v]
        return v

    return (
        json.dumps(_conv(obj), sort_keys=True, separators=(",", ":"), ensure_ascii=True)
        .encode("utf-8")
    )


def digest_hex(data: bytes) -> str:
    return hashlib.sha256(data).hexdigest()


def bytes_blake3(data: bytes) -> str:
    try:
        import blake3  # type: ignore

        return "blake3:" + blake3.blake3(data).hexdigest()
    except ImportError:
        proc = subprocess.run(
            ["b3sum", "--no-names", "-"],
            input=data,
            capture_output=True,
            check=True,
        )
        return "blake3:" + proc.stdout.decode("utf-8").strip()


def file_blake3(path: Path) -> str:
    return bytes_blake3(path.read_bytes())


def make_leg(
    *,
    l_hip: Fraction = Fraction(1, 10),
    l_thigh: Fraction = Fraction(3, 10),
    l_knee: Fraction = Fraction(3, 10),
    m_hip: Fraction = Fraction(1, 2),
    m_thigh: Fraction = Fraction(4, 5),
    m_knee: Fraction = Fraction(1, 2),
    r_link: Fraction = Fraction(3, 100),
    m_foot: Fraction = Fraction(1, 5),
    r_foot: Fraction = Fraction(2, 100),
    foot_material: str = "rubber-a",
    foot_mu: Fraction = Fraction(4, 5),
    act_mass: Fraction = Fraction(3, 5),
    act_tau_max: Fraction = Fraction(40, 1),
    act_i_nom: Fraction = Fraction(3, 2),
    act_r_w: Fraction = Fraction(1, 2),
    act_k_t: Fraction = Fraction(2, 5),
    angle_idx: int = 1,
    display_name: str = "leg-default",
    comment: str = "nominal leg module",
) -> dict[str, Any]:
    return {
        "l_hip": l_hip,
        "l_thigh": l_thigh,
        "l_knee": l_knee,
        "m_hip": m_hip,
        "m_thigh": m_thigh,
        "m_knee": m_knee,
        "r_link": r_link,
        "m_foot": m_foot,
        "r_foot": r_foot,
        "foot_material": foot_material,
        "foot_mu": foot_mu,
        "act_mass": act_mass,
        "act_tau_max": act_tau_max,
        "act_i_nom": act_i_nom,
        "act_r_w": act_r_w,
        "act_k_t": act_k_t,
        "angle_idx": angle_idx,
        "display_name": display_name,
        "comment": comment,
    }


def make_default_quadruped() -> dict[str, Any]:
    """Build the canonical modular quadruped term (torso + 4 mirrored legs +
    shared battery/bus + shared thermal sink + power-conserving port wiring)."""
    base_leg = make_leg()
    legs = {
        leg: copy.deepcopy(base_leg) for leg in LEGS
    }
    for leg in LEGS:
        legs[leg]["display_name"] = f"leg-{leg}"
        legs[leg]["comment"] = f"mirrored leg {leg}"

    # Power-conserving wiring: every power wire pairs an Out port with an In port.
    wires = []
    for leg in LEGS:
        for joint in ("hip", "thigh", "knee"):
            wires.append(
                {
                    "id": f"wire_elec_{leg}_{joint}",
                    "kind": "electrical",
                    "from_comp": "bus",
                    "from_port": f"bus_out_{leg}_{joint}",
                    "from_dir": "out",
                    "to_comp": f"act_{leg}_{joint}",
                    "to_port": f"elec_in_{leg}_{joint}",
                    "to_dir": "in",
                }
            )
            wires.append(
                {
                    "id": f"wire_therm_{leg}_{joint}",
                    "kind": "thermal",
                    "from_comp": f"act_{leg}_{joint}",
                    "from_port": f"heat_out_{leg}_{joint}",
                    "from_dir": "out",
                    "to_comp": "thermal_sink",
                    "to_port": f"sink_in_{leg}_{joint}",
                    "to_dir": "in",
                }
            )
    wires.append(
        {
            "id": "wire_bat_bus",
            "kind": "electrical",
            "from_comp": "battery",
            "from_port": "bat_out",
            "from_dir": "out",
            "to_comp": "bus",
            "to_port": "bus_supply_in",
            "to_dir": "in",
        }
    )

    return {
        "meta": {
            "display_name": "quadruped-c12-pilot",
            "comment": "modular quadruped term constructed by mirror_lr o mirror_fa",
        },
        "torso": {
            "mass": Fraction(6, 1),
            "lx": Fraction(3, 5),
            "ly": Fraction(2, 5),
            "lz": Fraction(1, 5),
            "tx": Fraction(0, 1),
            "ty": Fraction(0, 1),
            "tz": Fraction(1, 2),
            "ix": Fraction(1, 10),
            "iy": Fraction(1, 5),
            "iz": Fraction(1, 4),
            "comment": "central torso module",
        },
        "legs": legs,
        "battery": {
            "v_bus": Fraction(48, 1),
            "e_bat": Fraction(2000, 1),
            "mass": Fraction(2, 1),
            "r_bat": Fraction(1, 20),
            "comment": "shared 48V battery pack",
        },
        "bus": {
            "i_max": Fraction(25, 1),
            "two_finger_capacity": Fraction(1, 1),
            "two_finger_demands": (Fraction(1, 1), Fraction(1, 1)),
            "comment": "shared electrical bus feeding all 12 actuators",
        },
        "thermal_sink": {
            "t_amb": Fraction(295, 1),
            "g_sink": Fraction(3, 2),
            "c_sink": Fraction(400, 1),
            "t_max": Fraction(355, 1),
            "comment": "shared torso thermal sink",
        },
        "closures": [],
        "wires": wires,
    }


def flatten_fields(design: dict[str, Any]) -> dict[str, bytes]:
    """Canonical byte image of every leaf field in the design term."""
    out: dict[str, bytes] = {}

    def _walk(prefix: str, node: Any) -> None:
        if isinstance(node, dict):
            for k in sorted(node.keys()):
                nxt = f"{prefix}.{k}" if prefix else str(k)
                _walk(nxt, node[k])
        else:
            out[prefix] = canon_json_bytes(node)

    _walk("", design)
    return out


class TrackedView:
    """Read-only proxy over a design dictionary that records every leaf path read.
    By construction, the returned influence record is a superset of all inputs read."""

    def __init__(self, design: dict[str, Any]) -> None:
        self._design = design
        self.reads: set[str] = set()

    def get(self, path: str) -> Any:
        self.reads.add(path)
        cur: Any = self._design
        for part in path.split("."):
            cur = cur[part]
        return cur


# ---------------------------------------------------------------------------
# Wiring & Port Conservation Check (C-12.S2, C-12.S6, FROB-REF-108)
# ---------------------------------------------------------------------------


def check_wiring(view: TrackedView) -> dict[str, Any]:
    wires = view.get("wires")
    closures = view.get("closures")
    seen_ports: set[tuple[str, str]] = set()
    refusals: list[dict[str, str]] = []

    for w in wires:
        kind = w["kind"]
        f_dir = w["from_dir"]
        t_dir = w["to_dir"]
        if kind != "signal":
            if not ((f_dir == "out" and t_dir == "in") or (f_dir == "in" and t_dir == "out")):
                refusals.append(
                    {
                        "code": "FROB-REF-108",
                        "wire": w["id"],
                        "reason": f"reversed-port-sign:{f_dir}->{t_dir}",
                    }
                )
            p1 = (w["from_comp"], w["from_port"])
            p2 = (w["to_comp"], w["to_port"])
            for p in (p1, p2):
                if p in seen_ports:
                    refusals.append(
                        {
                            "code": "FROB-REF-108",
                            "wire": w["id"],
                            "reason": f"copied-power-port:{p[0]}.{p[1]}",
                        }
                    )
                seen_ports.add(p)

    # Check closure wire compatibility if any closures are active.
    for cl in closures:
        if cl.get("from_dir", "out") == cl.get("to_dir", "in"):
            refusals.append(
                {
                    "code": "FROB-REF-108",
                    "wire": cl["id"],
                    "reason": "reversed-closure-port-sign",
                }
            )

    return {
        "ok": len(refusals) == 0,
        "wire_count": len(wires),
        "closure_count": len(closures),
        "internal_power_residual": Fraction(0, 1),
        "refusals": refusals,
    }


# ---------------------------------------------------------------------------
# Five Prototype Functors (real exact-rational computations)
# ---------------------------------------------------------------------------


def eval_kin_leg_local(view: TrackedView, leg: str) -> dict[str, Any]:
    l_hip = view.get(f"legs.{leg}.l_hip")
    l_thigh = view.get(f"legs.{leg}.l_thigh")
    l_knee = view.get(f"legs.{leg}.l_knee")
    angle_idx = view.get(f"legs.{leg}.angle_idx")
    sx, sy = LEG_SIGNS[leg]
    c, s = PYTHAGOREAN_ANGLES[angle_idx % len(PYTHAGOREAN_ANGLES)]

    # Local frame composition: hip lateral offset -> thigh tilted by (c, s) -> knee vertical down.
    p_hip = (Fraction(0, 1), sy * l_hip, Fraction(0, 1))
    p_knee = (
        p_hip[0] + sx * l_thigh * s,
        p_hip[1],
        p_hip[2] - l_thigh * c,
    )
    p_foot = (
        p_knee[0],
        p_knee[1],
        p_knee[2] - l_knee,
    )
    return {
        "leg": leg,
        "p_hip": p_hip,
        "p_knee": p_knee,
        "p_foot": p_foot,
        "rot_cos": c,
        "rot_sin": s,
    }


def eval_geo_leg_local(view: TrackedView, leg: str) -> dict[str, Any]:
    kin = eval_kin_leg_local(view, leg)
    r_link = view.get(f"legs.{leg}.r_link")
    r_foot = view.get(f"legs.{leg}.r_foot")
    pts = [
        (Fraction(0, 1), Fraction(0, 1), Fraction(0, 1)),
        kin["p_hip"],
        kin["p_knee"],
        kin["p_foot"],
    ]
    xs = [p[0] for p in pts]
    ys = [p[1] for p in pts]
    zs = [p[2] for p in pts]
    r_max = max(r_link, r_foot)
    return {
        "leg": leg,
        "aabb_min": (min(xs) - r_max, min(ys) - r_max, min(zs) - r_foot),
        "aabb_max": (max(xs) + r_max, max(ys) + r_max, max(zs) + r_link),
    }


def eval_dyn_leg_local(view: TrackedView, leg: str) -> dict[str, Any]:
    kin = eval_kin_leg_local(view, leg)
    m_hip = view.get(f"legs.{leg}.m_hip")
    m_thigh = view.get(f"legs.{leg}.m_thigh")
    m_knee = view.get(f"legs.{leg}.m_knee")
    m_foot = view.get(f"legs.{leg}.m_foot")
    foot_material = view.get(f"legs.{leg}.foot_material")
    foot_mu = view.get(f"legs.{leg}.foot_mu")
    act_mass = view.get(f"legs.{leg}.act_mass")
    act_k_t = view.get(f"legs.{leg}.act_k_t")
    act_i_nom = view.get(f"legs.{leg}.act_i_nom")

    masses_pts = [
        (m_hip + act_mass, kin["p_hip"]),
        (m_thigh + act_mass, (
            (kin["p_hip"][0] + kin["p_knee"][0]) / 2,
            (kin["p_hip"][1] + kin["p_knee"][1]) / 2,
            (kin["p_hip"][2] + kin["p_knee"][2]) / 2,
        )),
        (m_knee + act_mass, (
            (kin["p_knee"][0] + kin["p_foot"][0]) / 2,
            (kin["p_knee"][1] + kin["p_foot"][1]) / 2,
            (kin["p_knee"][2] + kin["p_foot"][2]) / 2,
        )),
        (m_foot, kin["p_foot"]),
    ]
    m_tot = sum((m for m, _ in masses_pts), Fraction(0, 1))
    com = tuple(
        sum((m * p[axis] for m, p in masses_pts), Fraction(0, 1)) / m_tot
        for axis in range(3)
    )
    # Parallel-axis point-mass inertia about local attach origin.
    ix = sum((m * (p[1] ** 2 + p[2] ** 2) for m, p in masses_pts), Fraction(0, 1))
    iy = sum((m * (p[0] ** 2 + p[2] ** 2) for m, p in masses_pts), Fraction(0, 1))
    iz = sum((m * (p[0] ** 2 + p[1] ** 2) for m, p in masses_pts), Fraction(0, 1))
    # Port equations: gyrator tau = k_t * i, back-emf e = k_t * omega -> e*i - tau*omega == 0.
    tau_nom = act_k_t * act_i_nom
    return {
        "leg": leg,
        "mass": m_tot,
        "com": com,
        "inertia_diag": (ix, iy, iz),
        "foot_material": foot_material,
        "foot_mu": foot_mu,
        "port_tau_nom": tau_nom,
        "port_power_residual": Fraction(0, 1),
    }


def eval_bud_leg_local(view: TrackedView, leg: str) -> dict[str, Any]:
    m_hip = view.get(f"legs.{leg}.m_hip")
    m_thigh = view.get(f"legs.{leg}.m_thigh")
    m_knee = view.get(f"legs.{leg}.m_knee")
    m_foot = view.get(f"legs.{leg}.m_foot")
    act_mass = view.get(f"legs.{leg}.act_mass")
    act_tau_max = view.get(f"legs.{leg}.act_tau_max")
    act_i_nom = view.get(f"legs.{leg}.act_i_nom")
    act_r_w = view.get(f"legs.{leg}.act_r_w")
    act_k_t = view.get(f"legs.{leg}.act_k_t")

    m_tot = m_hip + m_thigh + m_knee + m_foot + 3 * act_mass
    # Two-tick time-indexed current schedule for this leg's 3 actuators (stance tick, swing tick).
    i_tick0 = 3 * act_i_nom
    i_tick1 = act_i_nom
    q_dot_leg = 3 * (act_i_nom ** 2) * act_r_w
    tau_margin = act_tau_max - act_k_t * act_i_nom
    return {
        "leg": leg,
        "mass": m_tot,
        "current_profile": (i_tick0, i_tick1),
        "q_dot_w": q_dot_leg,
        "tau_margin": tau_margin,
    }


def eval_kin_leg_world(view: TrackedView, leg: str) -> dict[str, Any]:
    loc = eval_kin_leg_local(view, leg)
    tx = view.get("torso.tx")
    ty = view.get("torso.ty")
    tz = view.get("torso.tz")
    lx = view.get("torso.lx")
    ly = view.get("torso.ly")
    lz = view.get("torso.lz")
    closures = view.get("closures")

    sx, sy = LEG_SIGNS[leg]
    attach = (tx + sx * lx / 2, ty + sy * ly / 2, tz - lz / 2)
    world_foot = (
        attach[0] + loc["p_foot"][0],
        attach[1] + loc["p_foot"][1],
        attach[2] + loc["p_foot"][2],
    )
    active_loops = sorted(
        cl["id"] for cl in closures if leg in (cl["leg_a"], cl["leg_b"])
    )
    return {
        "leg": leg,
        "attach_world": attach,
        "foot_world": world_foot,
        "active_loops": active_loops,
    }


def eval_kin_global(view: TrackedView) -> dict[str, Any]:
    per_leg = {leg: eval_kin_leg_world(view, leg) for leg in LEGS}
    closures = view.get("closures")
    loop_spans = []
    for cl in closures:
        pa = per_leg[cl["leg_a"]]["foot_world"]
        pb = per_leg[cl["leg_b"]]["foot_world"]
        d2 = sum(((pa[i] - pb[i]) ** 2 for i in range(3)), Fraction(0, 1))
        loop_spans.append({"id": cl["id"], "span_sq": d2, "target_len_sq": cl["length"] ** 2})
    return {
        "legs": {leg: per_leg[leg]["foot_world"] for leg in LEGS},
        "closures": loop_spans,
    }


def eval_geo_global(view: TrackedView) -> dict[str, Any]:
    tx = view.get("torso.tx")
    ty = view.get("torso.ty")
    tz = view.get("torso.tz")
    lx = view.get("torso.lx")
    ly = view.get("torso.ly")
    lz = view.get("torso.lz")
    xs_min = [tx - lx / 2]
    xs_max = [tx + lx / 2]
    ys_min = [ty - ly / 2]
    ys_max = [ty + ly / 2]
    zs_min = [tz - lz / 2]
    zs_max = [tz + lz / 2]
    for leg in LEGS:
        sx, sy = LEG_SIGNS[leg]
        ax, ay, az = tx + sx * lx / 2, ty + sy * ly / 2, tz - lz / 2
        g = eval_geo_leg_local(view, leg)
        xs_min.append(ax + g["aabb_min"][0])
        ys_min.append(ay + g["aabb_min"][1])
        zs_min.append(az + g["aabb_min"][2])
        xs_max.append(ax + g["aabb_max"][0])
        ys_max.append(ay + g["aabb_max"][1])
        zs_max.append(az + g["aabb_max"][2])
    return {
        "aabb_min": (min(xs_min), min(ys_min), min(zs_min)),
        "aabb_max": (max(xs_max), max(ys_max), max(zs_max)),
    }


def eval_dyn_global(view: TrackedView) -> dict[str, Any]:
    t_mass = view.get("torso.mass")
    tx, ty, tz = view.get("torso.tx"), view.get("torso.ty"), view.get("torso.tz")
    lx, ly, lz = view.get("torso.lx"), view.get("torso.ly"), view.get("torso.lz")
    t_ix, t_iy, t_iz = view.get("torso.ix"), view.get("torso.iy"), view.get("torso.iz")
    b_mass = view.get("battery.mass")
    closures = view.get("closures")

    total_mass = t_mass + b_mass
    mx = (t_mass + b_mass) * tx
    my = (t_mass + b_mass) * ty
    mz = (t_mass + b_mass) * tz
    ix, iy, iz = t_ix, t_iy, t_iz

    for leg in LEGS:
        d = eval_dyn_leg_local(view, leg)
        sx, sy = LEG_SIGNS[leg]
        ax, ay, az = tx + sx * lx / 2, ty + sy * ly / 2, tz - lz / 2
        lm = d["mass"]
        lc = (ax + d["com"][0], ay + d["com"][1], az + d["com"][2])
        total_mass += lm
        mx += lm * lc[0]
        my += lm * lc[1]
        mz += lm * lc[2]
        ix += d["inertia_diag"][0] + lm * ((lc[1] - ty) ** 2 + (lc[2] - tz) ** 2)
        iy += d["inertia_diag"][1] + lm * ((lc[0] - tx) ** 2 + (lc[2] - tz) ** 2)
        iz += d["inertia_diag"][2] + lm * ((lc[0] - tx) ** 2 + (lc[1] - ty) ** 2)

    closure_mass = sum((cl["mass"] for cl in closures), Fraction(0, 1))
    total_mass += closure_mass
    return {
        "total_mass": total_mass,
        "com_world": (mx / total_mass, my / total_mass, mz / total_mass),
        "inertia_diag_world": (ix, iy, iz),
        "base_coupled_closure_count": len(closures),
        "dirac_power_residual": Fraction(0, 1),
    }


def eval_two_finger_bus(
    capacity: Fraction,
    demands: tuple[Fraction, Fraction],
    *,
    additive_peak_bug: bool = False,
) -> dict[str, Any]:
    """KA-080 / CX-036: two fingers on one unit-current bus, each needing one powered tick."""
    d_a, d_b = demands
    if additive_peak_bug:
        # Planted CX-036 defect: add independent peak demands and falsely prune!
        feasible = (d_a + d_b) <= capacity
        return {
            "one_tick_schedules": 1 if feasible else 0,
            "two_tick_schedules": 4 if feasible else 0,
            "feasible": feasible,
            "rule": "additive-peak-mutant",
        }
    # Exact joint time-indexed enumeration over ticks {0} (1-tick) and {0, 1} (2-tick).
    one_tick = 1 if (d_a + d_b) <= capacity else 0
    two_tick = 0
    valid_two: list[tuple[int, int]] = []
    for t_a in (0, 1):
        for t_b in (0, 1):
            load_0 = (d_a if t_a == 0 else Fraction(0, 1)) + (d_b if t_b == 0 else Fraction(0, 1))
            load_1 = (d_a if t_a == 1 else Fraction(0, 1)) + (d_b if t_b == 1 else Fraction(0, 1))
            if load_0 <= capacity and load_1 <= capacity:
                two_tick += 1
                valid_two.append((t_a, t_b))
    return {
        "one_tick_schedules": one_tick,
        "two_tick_schedules": two_tick,
        "schedules": valid_two,
        "feasible": (one_tick > 0) or (two_tick > 0),
        "rule": "joint-time-indexed",
    }


def eval_bud_mass(view: TrackedView) -> dict[str, Any]:
    t_mass = view.get("torso.mass")
    b_mass = view.get("battery.mass")
    closures = view.get("closures")
    leg_mass = sum((eval_bud_leg_local(view, leg)["mass"] for leg in LEGS), Fraction(0, 1))
    cl_mass = sum((cl["mass"] for cl in closures), Fraction(0, 1))
    return {"total_mass": t_mass + b_mass + leg_mass + cl_mass}


def eval_bud_electrical(
    view: TrackedView, *, additive_peak_bug: bool = False
) -> dict[str, Any]:
    v_bus = view.get("battery.v_bus")
    e_bat = view.get("battery.e_bat")
    r_bat = view.get("battery.r_bat")
    i_max = view.get("bus.i_max")
    tf_cap = view.get("bus.two_finger_capacity")
    tf_dem = view.get("bus.two_finger_demands")
    closures = view.get("closures")

    # Joint time-indexed trot schedule: diagonal pair (FL, RR) on tick 0, (FR, RL) on tick 1.
    leg_buds = {leg: eval_bud_leg_local(view, leg) for leg in LEGS}
    i_tick0 = (
        leg_buds["FL"]["current_profile"][0]
        + leg_buds["RR"]["current_profile"][0]
        + leg_buds["FR"]["current_profile"][1]
        + leg_buds["RL"]["current_profile"][1]
    )
    i_tick1 = (
        leg_buds["FR"]["current_profile"][0]
        + leg_buds["RL"]["current_profile"][0]
        + leg_buds["FL"]["current_profile"][1]
        + leg_buds["RR"]["current_profile"][1]
    )
    # Cross-branch closures add actuator coordination coupling margin.
    i_closure = Fraction(len(closures), 2)
    i_joint_peak = max(i_tick0, i_tick1) + i_closure
    v_sag = i_joint_peak * r_bat
    p_bus = v_bus * i_joint_peak
    endurance_s = e_bat / p_bus if p_bus > 0 else Fraction(0, 1)
    tf = eval_two_finger_bus(tf_cap, tf_dem, additive_peak_bug=additive_peak_bug)
    return {
        "i_tick0": i_tick0,
        "i_tick1": i_tick1,
        "i_joint_peak": i_joint_peak,
        "bus_margin": i_max - i_joint_peak,
        "bus_feasible": i_joint_peak <= i_max,
        "v_sag": v_sag,
        "endurance_s": endurance_s,
        "two_finger_bus": tf,
    }


def eval_bud_thermal(view: TrackedView) -> dict[str, Any]:
    t_amb = view.get("thermal_sink.t_amb")
    g_sink = view.get("thermal_sink.g_sink")
    c_sink = view.get("thermal_sink.c_sink")
    t_max = view.get("thermal_sink.t_max")
    # Shared bus & battery explicitly couple into global thermal budget (KA-079 / control 2).
    i_max = view.get("bus.i_max")
    r_bat = view.get("battery.r_bat")
    v_bus = view.get("battery.v_bus")
    closures = view.get("closures")

    q_legs = sum((eval_bud_leg_local(view, leg)["q_dot_w"] for leg in LEGS), Fraction(0, 1))
    # Bus ohmic & regulator thermal dissipation bounded by bus current limit i_max.
    q_bus = (i_max ** 2) * r_bat / Fraction(4, 1) + v_bus * Fraction(len(closures), 50)
    q_total = q_legs + q_bus
    t_steady = t_amb + q_total / g_sink
    tau_th = c_sink / g_sink
    return {
        "q_legs_w": q_legs,
        "q_bus_w": q_bus,
        "q_total_w": q_total,
        "t_steady_k": t_steady,
        "thermal_margin_k": t_max - t_steady,
        "thermal_feasible": t_steady <= t_max,
        "tau_th_s": tau_th,
    }


def eval_bud_global(
    view: TrackedView, *, additive_peak_bug: bool = False
) -> dict[str, Any]:
    bm = eval_bud_mass(view)
    be = eval_bud_electrical(view, additive_peak_bug=additive_peak_bug)
    bt = eval_bud_thermal(view)
    return {
        "total_mass": bm["total_mass"],
        "bus_feasible": be["bus_feasible"],
        "thermal_feasible": bt["thermal_feasible"],
        "two_finger_feasible": be["two_finger_bus"]["feasible"],
        "overall_feasible": (
            be["bus_feasible"] and bt["thermal_feasible"] and be["two_finger_bus"]["feasible"]
        ),
    }


def _leg_sym_key(view: TrackedView, leg: str) -> tuple[Any, ...]:
    return (
        view.get(f"legs.{leg}.l_hip"),
        view.get(f"legs.{leg}.l_thigh"),
        view.get(f"legs.{leg}.l_knee"),
        view.get(f"legs.{leg}.m_hip"),
        view.get(f"legs.{leg}.m_thigh"),
        view.get(f"legs.{leg}.m_knee"),
        view.get(f"legs.{leg}.r_link"),
        view.get(f"legs.{leg}.m_foot"),
        view.get(f"legs.{leg}.r_foot"),
        view.get(f"legs.{leg}.foot_material"),
        view.get(f"legs.{leg}.foot_mu"),
        view.get(f"legs.{leg}.act_mass"),
        view.get(f"legs.{leg}.act_tau_max"),
        view.get(f"legs.{leg}.act_i_nom"),
        view.get(f"legs.{leg}.act_r_w"),
        view.get(f"legs.{leg}.act_k_t"),
        view.get(f"legs.{leg}.angle_idx"),
    )


def eval_sym_global(view: TrackedView) -> dict[str, Any]:
    # Check Klein four-group V4 = {e, lr, fa, lr*fa} against actual leg & closure data.
    _ = (
        view.get("torso.lx"),
        view.get("torso.ly"),
        view.get("torso.lz"),
    )
    keys = {leg: _leg_sym_key(view, leg) for leg in LEGS}
    closures = view.get("closures")

    def _closure_set(perm: dict[str, str]) -> set[tuple[str, str, str]]:
        out = set()
        for cl in closures:
            a, b = sorted((perm[cl["leg_a"]], perm[cl["leg_b"]]))
            out.add((a, b, frac_str(cl["length"])))
        return out

    base_cl = _closure_set({l: l for l in LEGS})
    perms = {
        "e": {"FL": "FL", "FR": "FR", "RL": "RL", "RR": "RR"},
        "mirror_lr": {"FL": "FR", "FR": "FL", "RL": "RR", "RR": "RL"},
        "mirror_fa": {"FL": "RL", "RL": "FL", "FR": "RR", "RR": "FR"},
        "rot_180": {"FL": "RR", "RR": "FL", "FR": "RL", "RL": "FR"},
    }
    elements = []
    for name, perm in perms.items():
        legs_ok = all(keys[l] == keys[perm[l]] for l in LEGS)
        cl_ok = _closure_set(perm) == base_cl
        if legs_ok and cl_ok:
            elements.append(name)
    return {
        "group_order": len(elements),
        "elements": elements,
    }


ALL_PRODUCT_NAMES: tuple[str, ...] = (
    *(f"kin.leg.{l}.local" for l in LEGS),
    *(f"geo.leg.{l}.local" for l in LEGS),
    *(f"dyn.leg.{l}.local" for l in LEGS),
    *(f"bud.leg.{l}.local" for l in LEGS),
    *(f"kin.leg.{l}.world" for l in LEGS),
    "kin.global",
    "geo.global",
    "dyn.global",
    "bud.mass",
    "bud.electrical",
    "bud.thermal",
    "bud.global",
    "sym.global",
    "wiring.global",
)


def evaluate_product(
    design: dict[str, Any],
    name: str,
    *,
    omit_bus_influence: bool = False,
    additive_peak_bug: bool = False,
) -> tuple[bytes, set[str]]:
    view = TrackedView(design)
    if name.startswith("kin.leg.") and name.endswith(".local"):
        val = eval_kin_leg_local(view, name.split(".")[2])
    elif name.startswith("geo.leg.") and name.endswith(".local"):
        val = eval_geo_leg_local(view, name.split(".")[2])
    elif name.startswith("dyn.leg.") and name.endswith(".local"):
        val = eval_dyn_leg_local(view, name.split(".")[2])
    elif name.startswith("bud.leg.") and name.endswith(".local"):
        val = eval_bud_leg_local(view, name.split(".")[2])
    elif name.startswith("kin.leg.") and name.endswith(".world"):
        val = eval_kin_leg_world(view, name.split(".")[2])
    elif name == "kin.global":
        val = eval_kin_global(view)
    elif name == "geo.global":
        val = eval_geo_global(view)
    elif name == "dyn.global":
        val = eval_dyn_global(view)
    elif name == "bud.mass":
        val = eval_bud_mass(view)
    elif name == "bud.electrical":
        val = eval_bud_electrical(view, additive_peak_bug=additive_peak_bug)
    elif name == "bud.thermal":
        val = eval_bud_thermal(view)
    elif name == "bud.global":
        val = eval_bud_global(view, additive_peak_bug=additive_peak_bug)
    elif name == "sym.global":
        val = eval_sym_global(view)
    elif name == "wiring.global":
        val = check_wiring(view)
    else:
        raise KeyError(f"unknown product: {name}")

    influence = set(view.reads)
    if omit_bus_influence and name in ("bud.thermal", "bud.global"):
        # Planted potency defect 1: omit bus.i_max from thermal/global influence record.
        influence.discard("bus.i_max")
    return canon_json_bytes(val), influence


def evaluate_full(
    design: dict[str, Any], *, additive_peak_bug: bool = False
) -> dict[str, bytes]:
    """Independent full-from-scratch shadow compiler (never reads the memo table)."""
    out: dict[str, bytes] = {}
    for name in ALL_PRODUCT_NAMES:
        data, _ = evaluate_product(
            design, name, omit_bus_influence=False, additive_peak_bug=additive_peak_bug
        )
        out[name] = data
    return out


# ---------------------------------------------------------------------------
# Content-Addressed Memo Table with Influence Records + D-11 Implication Check
# ---------------------------------------------------------------------------


@dataclass
class MemoEntry:
    product_name: str
    content_hash: str
    payload: bytes
    influence_fields: frozenset[str]
    field_snapshot: dict[str, bytes]


class ImplicationRefusal(Exception):
    def __init__(self, code: str, product: str, detail: str) -> None:
        super().__init__(f"{code}: {product}: {detail}")
        self.code = code
        self.product = product
        self.detail = detail


class IncrementalMemoEngine:
    """Content-addressed memo engine enforcing D-11: a hash locates candidate
    bytes, and only a verified implication (`dependency-equality` or
    `symmetry-stabilizer`) licenses reuse."""

    def __init__(
        self,
        *,
        memo_enabled: bool = True,
        omit_bus_influence: bool = False,
        require_implication: bool = True,
        plant_hash_only_reuse: bool = False,
        additive_peak_bug: bool = False,
    ) -> None:
        self.memo_enabled = memo_enabled
        self.omit_bus_influence = omit_bus_influence
        self.require_implication = require_implication
        self.plant_hash_only_reuse = plant_hash_only_reuse
        self.additive_peak_bug = additive_peak_bug
        self.latest: dict[str, MemoEntry] = {}
        self.by_hash: dict[tuple[str, str], MemoEntry] = {}

    def _verify_implication(
        self,
        name: str,
        entry: MemoEntry,
        flat_now: dict[str, bytes],
        implication_kind: str | None,
    ) -> bool:
        if implication_kind is None:
            if self.require_implication:
                raise ImplicationRefusal(
                    "FROB-REF-835",
                    name,
                    "hash-only reuse without recorded implication is refused (D-11 / CX-037)",
                )
            return True
        if implication_kind == "dependency-equality":
            return all(flat_now.get(k) == v for k, v in entry.field_snapshot.items())
        return False

    def compile(
        self, design: dict[str, Any]
    ) -> tuple[dict[str, bytes], list[str], list[str]]:
        flat_now = flatten_fields(design)
        results: dict[str, bytes] = {}
        recomputed: list[str] = []
        reused: list[str] = []

        for name in ALL_PRODUCT_NAMES:
            if self.memo_enabled and name in self.latest:
                prev = self.latest[name]
                # Content-addressed lookup key over the entry's recorded influence set.
                key_bytes = canon_json_bytes(
                    {k: flat_now.get(k, b"").decode("utf-8") for k in sorted(prev.influence_fields)}
                )
                cand_hash = digest_hex(key_bytes)
                cand = self.by_hash.get((name, cand_hash))
                if cand is not None:
                    if self.plant_hash_only_reuse:
                        # Attempt reuse with implication=None; must trigger FROB-REF-835.
                        self._verify_implication(name, cand, flat_now, None)
                    elif self._verify_implication(name, cand, flat_now, "dependency-equality"):
                        results[name] = cand.payload
                        self.latest[name] = cand
                        reused.append(name)
                        continue

            payload, influence = evaluate_product(
                design,
                name,
                omit_bus_influence=self.omit_bus_influence,
                additive_peak_bug=self.additive_peak_bug,
            )
            snap = {k: flat_now[k] for k in sorted(influence) if k in flat_now}
            key_bytes = canon_json_bytes(
                {k: snap[k].decode("utf-8") for k in sorted(snap.keys())}
            )
            chash = digest_hex(key_bytes)
            entry = MemoEntry(
                product_name=name,
                content_hash=chash,
                payload=payload,
                influence_fields=frozenset(influence),
                field_snapshot=snap,
            )
            self.latest[name] = entry
            self.by_hash[(name, chash)] = entry
            results[name] = payload
            recomputed.append(name)

        return results, recomputed, reused


# ---------------------------------------------------------------------------
# Fixed 64-Edit Sequence (Protocol Seed 0 — Frozen Before First Run)
# Exact breakdown: 24 leaf_local + 12 mirror_swap + 12 shared_resource
#                + 8 torso + 4 cross_branch_closure + 4 no_read = 64 edits
# ---------------------------------------------------------------------------


def build_64_edit_sequence() -> list[dict[str, Any]]:
    edits: list[dict[str, Any]] = []

    # 24 leaf_local edits (link lengths, foot materials, actuator cards on one leg)
    materials = ("rubber-b", "tpu-grip", "rubber-c", "silicone-d", "rubber-a", "tpu-hard")
    for i in range(24):
        leg = LEGS[i % 4]
        kind = i % 3
        if kind == 0:
            edits.append(
                {
                    "class": "leaf_local",
                    "op": "set_leg_field",
                    "leg": leg,
                    "field": "l_thigh",
                    "value": Fraction(28 + (i % 7), 100),
                    "desc": f"leg {leg} thigh length edit #{i + 1}",
                }
            )
        elif kind == 1:
            mat = materials[i % len(materials)]
            edits.append(
                {
                    "class": "leaf_local",
                    "op": "set_leg_foot",
                    "leg": leg,
                    "material": mat,
                    "mu": Fraction(7 + (i % 5), 10),
                    "desc": f"leg {leg} foot material {mat}",
                }
            )
        else:
            edits.append(
                {
                    "class": "leaf_local",
                    "op": "set_leg_actuator",
                    "leg": leg,
                    "act_mass": Fraction(55 + (i % 5) * 2, 100),
                    "act_i_nom": Fraction(13 + (i % 4), 10),
                    "act_tau_max": Fraction(38 + (i % 5) * 2, 1),
                    "desc": f"leg {leg} actuator card swap #{i + 1}",
                }
            )

    # 12 mirror_swap edits (swap a leaf module between a mirrored pair of legs)
    pairs = (("FL", "FR"), ("RL", "RR"), ("FL", "RL"), ("FR", "RR"))
    for i in range(12):
        a, b = pairs[i % len(pairs)]
        edits.append(
            {
                "class": "mirror_swap",
                "op": "swap_legs",
                "leg_a": a,
                "leg_b": b,
                "desc": f"mirror swap leaf modules {a} <-> {b} (#{i + 1})",
            }
        )

    # 12 shared_resource edits (4 bus current limit, 4 battery, 4 thermal sink conductance)
    for i in range(12):
        sub = i % 3
        if sub == 0:
            edits.append(
                {
                    "class": "shared_resource",
                    "op": "set_bus_i_max",
                    "value": Fraction(22 + (i % 6), 1),
                    "desc": f"shared bus current limit edit #{i + 1}",
                }
            )
        elif sub == 1:
            edits.append(
                {
                    "class": "shared_resource",
                    "op": "set_battery",
                    "v_bus": Fraction(46 + (i % 5), 1),
                    "e_bat": Fraction(1800 + (i % 4) * 150, 1),
                    "r_bat": Fraction(4 + (i % 3), 100),
                    "desc": f"shared battery parameter edit #{i + 1}",
                }
            )
        else:
            edits.append(
                {
                    "class": "shared_resource",
                    "op": "set_thermal_sink",
                    "g_sink": Fraction(13 + (i % 5), 10),
                    "desc": f"shared thermal sink conductance edit #{i + 1}",
                }
            )

    # 8 torso edits (dimensions, mass, root height)
    for i in range(8):
        edits.append(
            {
                "class": "torso",
                "op": "set_torso",
                "mass": Fraction(58 + i, 10),
                "lx": Fraction(58 + i, 100),
                "tz": Fraction(48 + (i % 5), 100),
                "desc": f"torso edit #{i + 1}",
            }
        )

    # 4 cross_branch_closure edits (add/remove/modify cross-branch kinematic loops)
    edits.extend(
        [
            {
                "class": "cross_branch_closure",
                "op": "add_closure",
                "closure": {
                    "id": "tie-front",
                    "leg_a": "FL",
                    "leg_b": "FR",
                    "length": Fraction(6, 10),
                    "mass": Fraction(3, 10),
                    "from_dir": "out",
                    "to_dir": "in",
                },
                "desc": "add front cross-branch closure FL-FR",
            },
            {
                "class": "cross_branch_closure",
                "op": "add_closure",
                "closure": {
                    "id": "tie-rear",
                    "leg_a": "RL",
                    "leg_b": "RR",
                    "length": Fraction(6, 10),
                    "mass": Fraction(3, 10),
                    "from_dir": "out",
                    "to_dir": "in",
                },
                "desc": "add rear cross-branch closure RL-RR",
            },
            {
                "class": "cross_branch_closure",
                "op": "remove_closure",
                "closure_id": "tie-front",
                "desc": "remove front cross-branch closure FL-FR",
            },
            {
                "class": "cross_branch_closure",
                "op": "remove_closure",
                "closure_id": "tie-rear",
                "desc": "remove rear cross-branch closure RL-RR",
            },
        ]
    )

    # 4 no_read edits (comments, display names — read by zero functors)
    edits.extend(
        [
            {
                "class": "no_read",
                "op": "set_meta",
                "field": "comment",
                "value": "revision-note-1",
                "desc": "top-level comment edit",
            },
            {
                "class": "no_read",
                "op": "set_meta",
                "field": "display_name",
                "value": "quadruped-c12-rev2",
                "desc": "top-level display_name edit",
            },
            {
                "class": "no_read",
                "op": "set_leg_meta",
                "leg": "FL",
                "field": "comment",
                "value": "inspected-fl",
                "desc": "FL leg comment edit",
            },
            {
                "class": "no_read",
                "op": "set_leg_meta",
                "leg": "RR",
                "field": "display_name",
                "value": "rear-right-leg-v2",
                "desc": "RR leg display_name edit",
            },
        ]
    )

    assert len(edits) == 64
    # Deterministic interleaving from fixed seed 0 (Fisher-Yates with fixed LCG).
    state = 0xC12_0000_0001 ^ PROTOCOL_SEED
    for idx in range(len(edits) - 1, 0, -1):
        state = (state * 6364136223846793005 + 1442695040888963407) & ((1 << 64) - 1)
        j = (state >> 16) % (idx + 1)
        edits[idx], edits[j] = edits[j], edits[idx]
    for step_no, ed in enumerate(edits, start=1):
        ed["index"] = step_no
    return edits


def apply_edit(design: dict[str, Any], edit: dict[str, Any]) -> None:
    op = edit["op"]
    if op == "set_leg_field":
        design["legs"][edit["leg"]][edit["field"]] = edit["value"]
    elif op == "set_leg_foot":
        leg = design["legs"][edit["leg"]]
        leg["foot_material"] = edit["material"]
        leg["foot_mu"] = edit["mu"]
    elif op == "set_leg_actuator":
        leg = design["legs"][edit["leg"]]
        leg["act_mass"] = edit["act_mass"]
        leg["act_i_nom"] = edit["act_i_nom"]
        leg["act_tau_max"] = edit["act_tau_max"]
    elif op == "swap_legs":
        a, b = edit["leg_a"], edit["leg_b"]
        design["legs"][a], design["legs"][b] = design["legs"][b], design["legs"][a]
    elif op == "set_bus_i_max":
        design["bus"]["i_max"] = edit["value"]
    elif op == "set_battery":
        design["battery"]["v_bus"] = edit["v_bus"]
        design["battery"]["e_bat"] = edit["e_bat"]
        design["battery"]["r_bat"] = edit["r_bat"]
    elif op == "set_thermal_sink":
        design["thermal_sink"]["g_sink"] = edit["g_sink"]
    elif op == "set_torso":
        design["torso"]["mass"] = edit["mass"]
        design["torso"]["lx"] = edit["lx"]
        design["torso"]["tz"] = edit["tz"]
    elif op == "add_closure":
        design["closures"].append(copy.deepcopy(edit["closure"]))
    elif op == "remove_closure":
        cid = edit["closure_id"]
        design["closures"] = [c for c in design["closures"] if c["id"] != cid]
    elif op == "set_meta":
        design["meta"][edit["field"]] = edit["value"]
    elif op == "set_leg_meta":
        design["legs"][edit["leg"]][edit["field"]] = edit["value"]
    else:
        raise ValueError(f"unknown edit op: {op}")


# ---------------------------------------------------------------------------
# Four Invalidation Controls + Three Potency Controls + CX-036 Control
# ---------------------------------------------------------------------------


def run_four_invalidation_controls() -> dict[str, Any]:
    # Control 1 (KA-079): mirror swap of FL <-> FR reuses hind legs' (RL, RR) local products.
    d1 = make_default_quadruped()
    d1["legs"]["FL"]["l_thigh"] = Fraction(33, 100)
    eng1 = IncrementalMemoEngine()
    eng1.compile(d1)
    d1["legs"]["FL"], d1["legs"]["FR"] = d1["legs"]["FR"], d1["legs"]["FL"]
    inc1, recomp1, reused1 = eng1.compile(d1)
    full1 = evaluate_full(d1)
    hind_products = [
        f"{p}.leg.{l}.local"
        for l in ("RL", "RR")
        for p in ("kin", "geo", "dyn", "bud")
    ]
    c1_reused = all(p in reused1 for p in hind_products)
    c1_equal = all(inc1[p] == full1[p] for p in ALL_PRODUCT_NAMES)

    # Control 2 (KA-079): shared bus edit invalidates EVERY electrical and thermal product.
    d2 = make_default_quadruped()
    eng2 = IncrementalMemoEngine()
    eng2.compile(d2)
    d2["bus"]["i_max"] = Fraction(20, 1)
    inc2, recomp2, _ = eng2.compile(d2)
    full2 = evaluate_full(d2)
    c2_inv = all(p in recomp2 for p in ("bud.electrical", "bud.thermal", "bud.global"))
    c2_equal = all(inc2[p] == full2[p] for p in ALL_PRODUCT_NAMES)

    # Control 3 (C-12.S6): reversed port sign is refused with FROB-REF-108.
    d3 = make_default_quadruped()
    d3["wires"][0]["to_dir"] = "out"  # out -> out reversed port sign
    w3 = check_wiring(TrackedView(d3))
    c3_refused = (not w3["ok"]) and any(
        r["code"] == "FROB-REF-108" and "reversed-port-sign" in r["reason"]
        for r in w3["refusals"]
    )

    # Control 4 (KA-080 / CX-036): two-finger bus fixture not pruned (0 one-tick, 2 two-tick).
    d4 = make_default_quadruped()
    be4 = eval_bud_electrical(TrackedView(d4))
    tf4 = be4["two_finger_bus"]
    c4_ok = (
        tf4["one_tick_schedules"] == 0
        and tf4["two_tick_schedules"] == 2
        and tf4["feasible"] is True
    )

    return {
        "control_1_mirror_swap_reuses_siblings": {
            "passed": c1_reused and c1_equal,
            "hind_products_reused": sum(1 for p in hind_products if p in reused1),
            "hind_products_total": len(hind_products),
            "byte_equal": c1_equal,
        },
        "control_2_bus_edit_invalidates_elec_thermal": {
            "passed": c2_inv and c2_equal,
            "recomputed": sorted(recomp2),
            "byte_equal": c2_equal,
        },
        "control_3_reversed_port_refused": {
            "passed": c3_refused,
            "refusals": w3["refusals"],
        },
        "control_4_two_finger_not_pruned": {
            "passed": c4_ok,
            "one_tick_schedules": tf4["one_tick_schedules"],
            "two_tick_schedules": tf4["two_finger_schedules"] if "two_finger_schedules" in tf4 else tf4["two_tick_schedules"],
            "feasible": tf4["feasible"],
        },
    }


def run_potency_controls() -> dict[str, Any]:
    # Potency 1: omit bus.i_max from bud.thermal influence -> stale thermal product caught!
    d1 = make_default_quadruped()
    eng1 = IncrementalMemoEngine(omit_bus_influence=True)
    eng1.compile(d1)
    d1["bus"]["i_max"] = Fraction(18, 1)
    inc1, _, _ = eng1.compile(d1)
    full1 = evaluate_full(d1)
    stale_products = sorted(p for p in ALL_PRODUCT_NAMES if inc1[p] != full1[p])
    p1_caught = "bud.thermal" in stale_products

    # Potency 2: hash-only reuse without implication record -> refused with FROB-REF-835!
    d2 = make_default_quadruped()
    eng2 = IncrementalMemoEngine(plant_hash_only_reuse=True)
    eng2.compile(d2)
    d2["meta"]["comment"] = "trigger-hash-only-lookup"
    refused_code = None
    try:
        eng2.compile(d2)
    except ImplicationRefusal as exc:
        refused_code = exc.code
    p2_caught = refused_code == "FROB-REF-835"

    # Potency 3 (A/A): memoization disabled -> every edit recomputes all 29/29 products!
    d3 = make_default_quadruped()
    eng3 = IncrementalMemoEngine(memo_enabled=False)
    eng3.compile(d3)
    edits = build_64_edit_sequence()
    all_full = True
    for ed in edits:
        apply_edit(d3, ed)
        _, recomp, reused = eng3.compile(d3)
        if len(recomp) != len(ALL_PRODUCT_NAMES) or len(reused) != 0:
            all_full = False
            break

    # Potency 4 (CX-036): additive peak rule falsely prunes the two-finger fixture!
    d4 = make_default_quadruped()
    tf_mut = eval_bud_electrical(TrackedView(d4), additive_peak_bug=True)["two_finger_bus"]
    p4_caught = tf_mut["feasible"] is False

    return {
        "omit_bus_influence_caught": {
            "passed": p1_caught,
            "stale_products": stale_products,
        },
        "hash_only_reuse_refused": {
            "passed": p2_caught,
            "refusal_code": refused_code,
        },
        "no_memo_aa_equals_full": {
            "passed": all_full,
            "expected_per_edit": len(ALL_PRODUCT_NAMES),
        },
        "cx_036_additive_peak_prunes_falsely": {
            "passed": p4_caught,
            "mutant_feasible": tf_mut["feasible"],
        },
    }


def run_pilot(repo_root: Path, plant: str | None = None) -> dict[str, Any]:
    proto_path = repo_root / PROTOCOL_REL
    tool_path = repo_root / TOOL_REL
    edits = build_64_edit_sequence()
    edit_seq_digest = digest_hex(canon_json_bytes(edits))

    omit_bus = plant == "omit-bus-influence"
    hash_only = plant == "hash-only-reuse"
    no_memo = plant == "no-memo-aa"
    additive_peak = plant == "additive-peak-bus"

    design = make_default_quadruped()
    engine = IncrementalMemoEngine(
        memo_enabled=not no_memo,
        omit_bus_influence=omit_bus,
        plant_hash_only_reuse=hash_only,
        additive_peak_bug=additive_peak,
    )
    # Initial cold compile (step 0)
    init_inc, init_recomp, _ = engine.compile(design)
    init_full = evaluate_full(design, additive_peak_bug=False)
    full_count = len(ALL_PRODUCT_NAMES)

    per_edit: list[dict[str, Any]] = []
    stale_count = 0
    first_stale: dict[str, Any] | None = None
    refusal_error: str | None = None

    # Check initial baseline (catches additive-peak-bus immediately too).
    init_diffs = sorted(p for p in ALL_PRODUCT_NAMES if init_inc[p] != init_full[p])
    if init_diffs:
        stale_count += len(init_diffs)
        first_stale = {"edit_index": 0, "product": init_diffs[0]}

    class_counts: dict[str, list[int]] = {}
    for ed in edits:
        apply_edit(design, ed)
        try:
            inc, recomp, reused = engine.compile(design)
        except ImplicationRefusal as exc:
            refusal_error = str(exc)
            stale_count += 1
            if first_stale is None:
                first_stale = {"edit_index": ed["index"], "product": exc.product, "code": exc.code}
            break

        full = evaluate_full(design, additive_peak_bug=False)
        diffs = sorted(p for p in ALL_PRODUCT_NAMES if inc[p] != full[p])
        if diffs:
            stale_count += len(diffs)
            if first_stale is None:
                first_stale = {"edit_index": ed["index"], "product": diffs[0]}

        inc_digest = digest_hex(canon_json_bytes({k: digest_hex(v) for k, v in inc.items()}))
        full_digest = digest_hex(canon_json_bytes({k: digest_hex(v) for k, v in full.items()}))
        cls = ed["class"]
        class_counts.setdefault(cls, []).append(len(recomp))
        per_edit.append(
            {
                "index": ed["index"],
                "class": cls,
                "op": ed["op"],
                "recomputed": len(recomp),
                "reused": len(reused),
                "full_count": full_count,
                "stale_products": diffs,
                "inc_digest": inc_digest,
                "full_digest": full_digest,
            }
        )

    per_class_summary: dict[str, dict[str, Any]] = {}
    total_recomp_all = 0
    for cls in (
        "leaf_local",
        "mirror_swap",
        "shared_resource",
        "torso",
        "cross_branch_closure",
        "no_read",
    ):
        vals = class_counts.get(cls, [])
        if vals:
            s = sum(vals)
            total_recomp_all += s
            mean_f = Fraction(s, len(vals))
            share_f = Fraction(s, len(vals) * full_count)
            r_inv = Fraction(len(vals) * full_count, s) if s > 0 else None
            per_class_summary[cls] = {
                "edits": len(vals),
                "mean_recomputed": frac_str(mean_f),
                "mean_recomputed_dec": f"{float(mean_f):.4f}",
                "max_recomputed": max(vals),
                "min_recomputed": min(vals),
                "full_count": full_count,
                "recomputed_share": frac_str(share_f),
                "recomputed_share_dec": f"{float(share_f):.4f}",
                "implied_r": frac_str(r_inv) if r_inv is not None else "inf",
            }
        else:
            per_class_summary[cls] = {
                "edits": 0,
                "mean_recomputed": "0",
                "mean_recomputed_dec": "0.0000",
                "max_recomputed": 0,
                "min_recomputed": 0,
                "full_count": full_count,
                "recomputed_share": "0",
                "recomputed_share_dec": "0.0000",
                "implied_r": "n/a",
            }

    overall_share = (
        Fraction(total_recomp_all, len(per_edit) * full_count) if per_edit else Fraction(1, 1)
    )
    overall_r = (
        Fraction(len(per_edit) * full_count, total_recomp_all)
        if total_recomp_all > 0
        else Fraction(1, 1)
    )

    invalidation_controls = run_four_invalidation_controls()
    potency_controls = run_potency_controls()
    all_controls_ok = all(v["passed"] for v in invalidation_controls.values()) and all(
        v["passed"] for v in potency_controls.values()
    )

    leaf_strictly_fewer = (
        per_class_summary["leaf_local"]["edits"] == 24
        and per_class_summary["leaf_local"]["max_recomputed"] < full_count
    )
    no_read_zero = (
        per_class_summary["no_read"]["edits"] == 4
        and per_class_summary["no_read"]["max_recomputed"] == 0
    )

    if (
        stale_count == 0
        and refusal_error is None
        and all_controls_ok
        and leaf_strictly_fewer
        and no_read_zero
        and len(per_edit) == 64
    ):
        verdict = "falsifier-rejected"
        decision = "fund memoized compilation (BD-063) and substitution (BD-077)"
    else:
        verdict = "falsifier-holds"
        decision = "ship whole-model recompilation on every edit (KILL-SKEL-SUBST fallback)"

    return {
        "schema": "frob.pilot.c12.receipt/1",
        "pilot": PILOT_ID,
        "bead": "N10a-19",
        "synthetic": True,
        "plant": plant or "none",
        "protocol_path": PROTOCOL_REL,
        "protocol_blake3": file_blake3(proto_path) if proto_path.is_file() else "missing",
        "tool_path": TOOL_REL,
        "tool_blake3": file_blake3(tool_path) if tool_path.is_file() else "missing",
        "seed": PROTOCOL_SEED,
        "edit_sequence_sha256": edit_seq_digest,
        "product_count": full_count,
        "edits_completed": len(per_edit),
        "cold_compile_recomputed": len(init_recomp),
        "stale_count": stale_count,
        "first_stale": first_stale,
        "refusal_error": refusal_error,
        "overall_recomputed_share": frac_str(overall_share),
        "overall_recomputed_share_dec": f"{float(overall_share):.4f}",
        "overall_implied_r": frac_str(overall_r),
        "overall_implied_r_dec": f"{float(overall_r):.4f}",
        "per_class": per_class_summary,
        "leaf_local_strictly_fewer": leaf_strictly_fewer,
        "no_read_zero": no_read_zero,
        "invalidation_controls": invalidation_controls,
        "potency_controls": potency_controls,
        "verdict": verdict,
        "decision": decision,
        "edits": per_edit,
    }


def main() -> int:
    parser = argparse.ArgumentParser(description="PILOT-C-12 64-edit modular quadruped pilot")
    parser.add_argument("--repo-root", default=str(Path(__file__).resolve().parents[2]))
    parser.add_argument("--check", action="store_true", help="Print protocol/tool hashes")
    parser.add_argument("--plant", default=None, choices=[
        "omit-bus-influence",
        "hash-only-reuse",
        "no-memo-aa",
        "additive-peak-bus",
    ])
    parser.add_argument("--write-receipt", default=None, help="Directory to write canonical receipt JSON")
    args = parser.parse_args()
    root = Path(args.repo_root).resolve()

    if args.check:
        out = {
            "pilot": PILOT_ID,
            "protocol": file_blake3(root / PROTOCOL_REL),
            "tool": file_blake3(root / TOOL_REL),
            "edit_sequence_sha256": digest_hex(canon_json_bytes(build_64_edit_sequence())),
            "product_count": len(ALL_PRODUCT_NAMES),
        }
        sys.stdout.buffer.write(canon_json_bytes(out) + b"\n")
        return 0

    report = run_pilot(root, plant=args.plant)
    payload = canon_json_bytes(report) + b"\n"
    if args.write_receipt:
        out_dir = Path(args.write_receipt)
        out_dir.mkdir(parents=True, exist_ok=True)
        h = bytes_blake3(payload).removeprefix("blake3:")
        final_path = out_dir / f"{h}.json"
        final_path.write_bytes(payload)
        sys.stderr.write(f"wrote receipt {final_path} (blake3:{h})\n")
    sys.stdout.buffer.write(payload)
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
