#!/usr/bin/env python3
"""Analyze exported contact states for pilot N38a-11, rows 19 and 20.

Run `python contact_conditioning.py path/to/pose*.json` with NumPy and mpmath.
Each JSON file holds one pose with M (inertia matrix), J (contact rows), D
(stiffness diagonal), robot, model_digest, source, seed, pose (integer index),
and impedance ("default" or "near-rigid"). Source is "development-oracle" or
"referee:fs_mbd@<commit>". Diagnostic exports from the external MuJoCo engine
use "mujoco-c-f64@<native sha256>" and carry a stiffness-profile digest.
Groups are never pooled across models, engine pins or supplied MuJoCo profiles.
Output is a survey of the supplied poses. It does not register a pilot or gate.
"""

import argparse
import hashlib
import json
import platform
import re
from pathlib import Path

import mpmath as mp
import numpy as np


UNIT_ROUNDOFF = {"half": 2**-11, "single": 2**-24, "double": 2**-53}
RECORDED_G1_RANGES = {
    "default": {"raw": (3e4, 1e5), "scaled": (2e3, 9e3)},
    "near-rigid": {"raw": (2e6, 3e6), "scaled": (2e5, 5e5)},
}
# Referee inputs include six free-base coordinates and three rows per site.
SURVEY_SHAPES = {"g1-reduced-30": (29, 2), "quadruped-12": (12, 4), "threshold-cart-75": (4, 4)}
STACK_FIELDS = ("stack_receipt", "stack_dev", "fsim_pin", "fsim_revision", "fsim_dirty")


def finite_array(value, name, ndim):
    array = np.asarray(value)
    if array.dtype.kind not in "fiu" or array.ndim != ndim:
        raise ValueError(f"{name} must be a numeric array of rank {ndim}")
    array = array.astype(np.float64)
    if not np.isfinite(array).all():
        raise ValueError(f"{name} must be finite")
    return array


def contact_hessian(mass, jacobian, stiffness):
    mass = finite_array(mass, "M", 2)
    if not mass.size or mass.shape[0] != mass.shape[1]:
        raise ValueError("M must be nonempty and square")
    if not np.allclose(mass, mass.T, atol=0, rtol=1e-13):
        raise ValueError("M must be symmetric")
    mass = mass * 0.5 + mass.T * 0.5
    np.linalg.cholesky(mass)
    jacobian = finite_array(jacobian, "J", 2)
    stiffness = finite_array(stiffness, "D", 1)
    if jacobian.shape != (len(stiffness), len(mass)) or not len(stiffness):
        raise ValueError("J must have one row per stiffness and one column per coordinate")
    if np.any(stiffness < 0):
        raise ValueError("contact stiffness must be nonnegative")
    weighted = np.sqrt(stiffness)[:, None] * jacobian
    with np.errstate(over="raise", invalid="raise"):
        hessian = mass + weighted.T @ weighted
        scale = 1 / np.sqrt(np.diag(hessian))
        scaled = (hessian * scale[:, None]) * scale[None, :]
    return hessian, (scaled * 0.5 + scaled.T * 0.5)


def condition(matrix):
    eigenvalues = np.linalg.eigvalsh(matrix)
    if eigenvalues[0] <= 0 or not np.all(np.isfinite(eigenvalues)):
        raise ValueError("Hessian is not numerically positive definite")
    kappa = float(eigenvalues[-1] / eigenvalues[0])
    if not np.isfinite(kappa):
        raise ValueError("condition number out of range")
    return kappa


def checked_condition(matrix, computed):
    # Independent 50-digit eigensolve of the very same binary64 matrix.
    with mp.workdps(50):
        eigenvalues = mp.eigsy(mp.matrix(matrix.tolist()), eigvals_only=True)
        if eigenvalues[0] <= 0:
            raise ValueError("extended-precision check found non-positive eigenvalue")
        reference = float(eigenvalues[len(eigenvalues) - 1] / eigenvalues[0])
    if not np.isclose(computed, reference, rtol=1e-7, atol=0):
        raise ValueError(f"double and extended-precision condition mismatch: {computed} vs {reference}")
    return reference


def half_cholesky(matrix):
    """Right-looking Cholesky, rounding each multiply and subtraction to f16."""
    factor = np.tril(matrix.astype(np.float16))
    for k in range(len(factor)):
        pivot = factor[k, k]
        if pivot <= 0 or not np.isfinite(pivot):
            raise np.linalg.LinAlgError("nonpositive half-precision pivot")
        factor[k, k] = np.sqrt(pivot)
        column = factor[k + 1 :, k]
        column /= factor[k, k]
        factor[k + 1 :, k + 1 :] -= np.outer(column, column)
    return np.tril(factor).astype(np.float32)


def refinement(matrix, rhs):
    """Solve scaled H x=b using an f16 factor, f32 solves, updates and residuals.

    Working accuracy means normwise backward error <= single unit roundoff.
    The right-hand side is a reproducible, nonzero probe per seed and pose.
    """
    matrix = matrix.astype(np.float32)
    rhs = np.asarray(rhs, dtype=np.float32)
    def norm(a):
        return float(np.linalg.norm(a, np.inf))
    try:
        with np.errstate(over="raise", invalid="raise", divide="raise"):
            factor = half_cholesky(matrix)

            def solve(b):
                y = np.linalg.solve(factor, b)
                return np.linalg.solve(factor.T, y)

            x = solve(rhs)
            initial = norm(rhs - matrix @ x)
            if not np.isfinite(initial):
                return True, True
            converged_by_five = False
            norm_h = norm(matrix)
            norm_b = norm(rhs)
            residual_norm = initial
            for step in range(11):
                residual = rhs - matrix @ x
                residual_norm = norm(residual)
                if not np.isfinite(residual_norm):
                    return True, True
                if step <= 5 and residual_norm <= UNIT_ROUNDOFF["single"] * (norm_h * norm(x) + norm_b):
                    converged_by_five = True
                if residual_norm == 0:
                    break
                if step < 10:
                    x += solve(residual)
            return (not converged_by_five) and initial != 0 and residual_norm >= initial, not converged_by_five
    except (np.linalg.LinAlgError, FloatingPointError):
        return True, True


def compare(observed, recorded):
    lo, hi = observed
    lower, upper = recorded
    return {
        "observed": observed,
        "recorded": recorded,
        "status": "reproduced" if lower <= lo <= hi <= upper else "differs",
        "within_factor_10": lower / 10 <= lo <= lower * 10 and upper / 10 <= hi <= upper * 10,
    }


def check_source(metadata):
    receipt = metadata.get("stack_receipt")
    if not isinstance(receipt, str) or not re.fullmatch(r"sr:[a-f0-9]{64}", receipt):
        raise ValueError("invalid stack receipt")
    # Unknown is distinct from clean. The export includes both fields even
    # on a worker with no Git history or reported dependency revision.
    if not all(key in metadata for key in STACK_FIELDS):
        raise ValueError("missing dynamics provenance")
    pin, revision, dirty = (metadata[key] for key in ("fsim_pin", "fsim_revision", "fsim_dirty"))
    if (not isinstance(pin, str) or not re.fullmatch(r"[a-f0-9]{40}", pin)
            or type(metadata["stack_dev"]) is not bool
            or (dirty is not None and (type(dirty) is not bool or revision is None))
            or (revision is not None and (not isinstance(revision, str)
                                          or not re.fullmatch(r"[a-f0-9]{40}", revision)))):
        raise ValueError("missing dynamics provenance")
    source = metadata["source"]
    if source != "development-oracle" and (
            source != "referee:fs_mbd@" + pin
            or pin != revision or dirty is not False or metadata["stack_dev"]):
        raise ValueError("referee source does not match the clean pin")


def check_export(pose):
    check_source(pose)
    joints, sites = SURVEY_SHAPES[pose["robot"]]
    if (len(pose["M"]) != 6 + joints or len(pose["J"]) != 3 * sites
            or len(finite_array(pose["joint_position"], "q", 1)) != joints
            or finite_array(pose["stance_points_m"], "sites", 2).shape != (sites, 3)):
        raise ValueError("wrong survey model dimensions")
    if not re.fullmatch(r"[a-f0-9]{64}", pose["model_digest"]):
        raise ValueError("invalid model digest")


def read_groups(paths):
    groups = {}
    for path in paths:
        try:
            raw = path.read_bytes()
            pose = json.loads(raw)
            key = tuple(pose[k] for k in ("robot", "model_digest", "source", "seed", "impedance"))
            robot, digest, source, seed, impedance = key
            if not isinstance(robot, str) or not robot or not isinstance(digest, str) or not digest:
                raise ValueError("robot and model_digest are required")
            if not isinstance(source, str) or not re.fullmatch(
                r"development-oracle|referee:fs_mbd@[a-f0-9]{40}|mujoco-c-f64@[a-f0-9]{64}", source
            ):
                raise ValueError("invalid dynamics source")
            profile = None
            if source.startswith("mujoco-c-f64@"):
                profile = pose.get("stiffness_profile_sha256")
                if not isinstance(profile, str) or not re.fullmatch(r"[a-f0-9]{64}", profile):
                    raise ValueError("invalid MuJoCo stiffness profile digest")
            if impedance not in RECORDED_G1_RANGES:
                raise ValueError("unknown impedance")
            index = pose["pose"]
            if any(type(x) is not int or x < 0 for x in (index, seed)):
                raise ValueError("pose index and seed must be nonnegative integers")
            samples = groups.setdefault((*key, profile), {})
            if index in samples:
                raise ValueError(f"duplicate pose {index}")
            if "stack_receipt" in pose or source.startswith("referee:"):
                check_export(pose)
            raw_h, scaled_h = contact_hessian(pose["M"], pose["J"], pose["D"])
            rng = np.random.default_rng(np.random.SeedSequence([seed, index]))
            rhs = rng.choice([-1.0, 1.0], size=len(raw_h))
            outright, slow = refinement(scaled_h, rhs)
            samples[index] = {
                "input": str(path), "sha256": hashlib.sha256(raw).hexdigest(),
                "raw": condition(raw_h), "scaled": condition(scaled_h),
                "fails_outright": outright, "not_converged_in_5": slow,
            }
            if "stack_receipt" in pose:
                keys = (*STACK_FIELDS, "mass_kg", "omitted_mass_kg", "omitted_rigid_attachments")
                samples[index]["model"] = {k: pose[k] for k in keys if k in pose}
                samples[index]["model"]["stiffness"] = pose["D"]
                # For the G1 paired comparison require the same pose, inertia
                # and material-point Jacobian at both stiffness settings.
                state = [pose[k] for k in ("joint_position", "M", "J", "stance_points_m")]
                samples[index]["state_sha256"] = hashlib.sha256(json.dumps(state).encode()).hexdigest()
        except (TypeError, KeyError, ValueError, FloatingPointError, np.linalg.LinAlgError) as exc:
            raise ValueError(f"{path}: {exc}") from exc
    return groups


def summarize(key, samples):
    robot, digest, source, seed, impedance, profile = key
    poses = [dict(pose=k, **samples[k]) for k in sorted(samples)]
    result = dict(robot=robot, model_digest=digest, source=source, seed=seed, impedance=impedance, poses=poses)
    if any("model" in p for p in poses):
        metadata = poses[0].get("model")
        if not metadata or any(p.pop("model", None) != metadata for p in poses):
            raise ValueError("mixed stack, mass or impedance in a survey")
        result.update(metadata)
    if profile is not None:
        result["stiffness_profile_sha256"] = profile
    count = len(poses)
    for flag in ("fails_outright", "not_converged_in_5"):
        result[flag] = sum(p[flag] for p in poses) / count
    for kind in ("raw", "scaled"):
        extrema = [pick(poses, key=lambda p: p[kind]) for pick in (min, max)]
        extent = [p[kind] for p in extrema]
        # Repeat only the extremal solves at high precision; guard against the
        # exported file changing between analysis and the independent check.
        references = []
        for p in extrema:
            raw = Path(p["input"]).read_bytes()
            if hashlib.sha256(raw).hexdigest() != p["sha256"]:
                raise ValueError(f"pose changed during analysis: {p['input']}")
            obj = json.loads(raw)
            raw_h, scaled_h = contact_hessian(obj["M"], obj["J"], obj["D"])
            references.append(checked_condition(raw_h if kind == "raw" else scaled_h, p[kind]))
        summary = {"range": extent, "extended_precision_extrema": references}
        summary["unit_roundoff_risk_share"] = {
            name: sum(p[kind] * u >= 1 for p in poses) / count for name, u in UNIT_ROUNDOFF.items()
        }
        if profile is None and robot == "g1-reduced-30" and count == 201:
            summary["row20_comparison"] = compare(extent, RECORDED_G1_RANGES[impedance][kind])
        result[kind] = summary
    if profile is None and impedance == "default" and count >= 200:
        half_share = result["scaled"]["unit_roundoff_risk_share"]["half"]
        result["row19_share_within_recorded_range"] = {
            "scaled_half_risk": 0.37 <= half_share <= 0.64,
            "fails_outright": 0.09 <= result["fails_outright"] <= 0.18,
        }
    return result


def pilot_observations(surveys, seed, row):
    """Reduce the complete PT-19/20 export, leaving diagnostic runs separate."""
    if row not in (19, 20):
        raise ValueError("expected PT-19 or PT-20")
    g1 = "g1-reduced-30"
    names = tuple(SURVEY_SHAPES)
    wanted = {(n, "default") for n in names} | {(g1, "near-rigid")}
    groups = {(s["robot"], s["impedance"]): s for s in surveys}
    if len(groups) != len(surveys) or groups.keys() != wanted:
        raise ValueError("missing or duplicate robot/impedance group")
    if len({s["source"] for s in surveys}) != 1 or any(s["seed"] != seed for s in surveys):
        raise ValueError("mixed source or seed")
    source = surveys[0]["source"]
    if not re.fullmatch(r"development-oracle|referee:fs_mbd@[a-f0-9]{40}", source):
        raise ValueError("only the named survey sources can be compared")
    humanoid = groups[g1, "default"]
    if humanoid["model_digest"] != groups[g1, "near-rigid"]["model_digest"]:
        raise ValueError("humanoid changed with impedance")
    for survey in surveys:
        check_source(survey)
    if any(s[k] != humanoid[k] for s in surveys for k in STACK_FIELDS):
        raise ValueError("mixed stack or dynamics revision")
    for s in surveys:
        poses = s["poses"]
        if [p["pose"] for p in poses] != list(range(201)):
            raise ValueError("need 201 consecutive indexed poses per group")
        if not re.fullmatch(r"[a-f0-9]{64}", s["model_digest"]):
            raise ValueError("invalid model digest")
        if len({p.get("state_sha256") for p in poses}) != len(poses):
            raise ValueError("repeated or missing pose states")
        if any(not re.fullmatch(r"[a-f0-9]{64}", p.get(k, "")) for p in poses
               for k in ("state_sha256", "sha256")):
            raise ValueError("missing input or state hash")
        diagonal = [1e3, 1e3, 1e4] if s["impedance"] == "default" else [1e5, 1e5, 1e6]
        if s.get("stiffness") != diagonal * (2 if s["robot"] == g1 else 4):
            raise ValueError("unexpected stance or impedance")
        if s["robot"] == g1 and (s.get("omitted_rigid_attachments") != 8 or
                not np.isclose(s.get("omitted_mass_kg", 0), 1.377, rtol=0, atol=1e-9)
                or not np.isclose(s.get("mass_kg", 0), 31.96314202, rtol=0, atol=1e-8)):
            raise ValueError("missing G1 reduction")
        for field in ("raw", "scaled"):
            values = [p[field] for p in poses]
            if any(not np.isfinite(k) or k < 1 for k in values) or s[field]["range"] != [min(values), max(values)]:
                raise ValueError("extrema do not match poses")
            if not np.allclose(s[field]["extended_precision_extrema"], s[field]["range"], rtol=1e-7, atol=0):
                raise ValueError("extended precision extrema do not match")
            for name, u in UNIT_ROUNDOFF.items():
                if s[field]["unit_roundoff_risk_share"][name] != sum(k*u >= 1 for k in values)/len(poses):
                    raise ValueError("risk count does not match poses")
        for flag in ("fails_outright", "not_converged_in_5"):
            if any(not isinstance(p[flag], bool) for p in poses) or s[flag] != sum(p[flag] for p in poses)/len(poses):
                raise ValueError("refinement count does not match poses")
    for first, second in zip(humanoid["poses"], groups[g1, "near-rigid"]["poses"], strict=True):
        if not first.get("state_sha256") or first["state_sha256"] != second.get("state_sha256"):
            raise ValueError("G1 paired pose, M or J changed")
    chosen = ([groups[n, "default"] for n in names] if row == 19
              else [humanoid, groups[g1, "near-rigid"]])
    # Store every observation and its input hash without temporary absolute paths.
    tables = []
    for group in chosen:
        poses = [{k: v for k, v in p.items() if k != "input"} for p in group["poses"]]
        tables.append({**group, "poses": poses})
    result = dict(source=source, surveys=tables, sampling="201 seeded poses per robot, symmetric leg "
                  "flexion, independent G1 upper-body perturbations and cart wheel angles, three "
                  "translational rows per stance point", reduction="g1-reduced-30 (31.96314202 kg, "
                  "8 omitted rigid attachments totalling 1.377 kg) substitutes for the historical "
                  "35.1 kg humanoid. Other robots are substitutes.")
    if row == 19:
        risk = [100 * g["scaled"]["unit_roundoff_risk_share"]["half"] for g in chosen]
        failures = [100 * g["fails_outright"] for g in chosen]
        result["values"] = dict(unit_roundoff_f16="1/2048",
                                kappa_u_ge_1_share_pct=f"{min(risk)}..{max(risk)}",
                                refinement_fails_share_pct=f"{min(failures)}..{max(failures)}")
    else:
        values = dict(poses_total=len(humanoid["poses"]))
        comparisons = []
        for group in chosen:
            impedance = group["impedance"]
            for kind in ("raw", "scaled"):
                obs = group[kind]["range"]
                compared = compare(obs, RECORDED_G1_RANGES[impedance][kind])
                comparisons.append(compared["within_factor_10"])
                name = "default_impedance" if impedance == "default" else "near_rigid"
                values[f"kappa2_{kind}_{name}"] = f"{obs[0]}..{obs[1]}"
                if impedance == "default":
                    values[f"kappa2_{kind}_min"] = str(obs[0])
                    values[f"kappa2_{kind}_max"] = str(obs[1])
        result.update(values=values, within_factor_10=all(comparisons))
    return result


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("pose", type=Path, nargs="+")
    args = parser.parse_args()
    try:
        groups = read_groups(args.pose)
        output = {
            "environment": dict(machine=platform.machine(), platform=platform.platform(), python=platform.python_version(),
                                numpy=np.__version__, mpmath=mp.__version__),
            "surveys": [summarize(k, groups[k]) for k in sorted(groups)],
        }
        print(json.dumps(output, allow_nan=False, sort_keys=True))
    except (OSError, ValueError) as exc:
        parser.exit(2, f"contact conditioning: {exc}\n")


if __name__ == "__main__":
    main()
