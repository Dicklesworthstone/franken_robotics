"""G1 arm command-to-response: identifiability, calibration fit, and scoring of frozen predictions.

Data: tools/kitchen_demo/g1_teleop_data.py (Unitree's G1_Dex3_ToastedBread teleoperation, 30 fps, commanded and
measured arm joint positions only). Status: at most Parity (published-anchor): the episodes are curated and carry no
unit ids, firmware or attempt denominators.

    python3 -I tools/kitchen_demo/g1_teleop_parity.py identify --work <work dir> --out <identify.json>
    python3 -I tools/kitchen_demo/g1_teleop_parity.py freeze --work DIR --identify identify.json \
        --kitchen kitchen_predictions.txt --out identified_predictions.npz --record frozen.json
    python3 -I tools/kitchen_demo/g1_teleop_parity.py score --work DIR --record frozen.json \
        --record-sha256 HASH --kitchen-sha256 HASH --identified-sha256 HASH --out score.json

Retain the three freeze hashes independently before opening held-out states. New fits omit the 42 band
episodes. Use --prediction-dir DIR to relocate prediction files without editing the frozen record.
The lag verdict reports full interval width and maximum distance from the effective lag to either
endpoint. A numerical score remains descriptive until the one-frame criterion is specified prospectively.
"""

from __future__ import annotations

import argparse
import hashlib
import io
import json
import math
import sys
import zipfile
from pathlib import Path

import numpy as np

if __package__:
    from . import g1_teleop_data as data
else:
    # The documented -I invocation omits even the script directory from sys.path.
    sys.path.insert(0, str(Path(__file__).resolve().parent))
    import g1_teleop_data as data

# Immutable v1 pre-score record in c41688ac. Only this historical file omits dimensions and fit IDs.
V1_SHA256 = "43b5e27904611f55e9e8526a25efb455bca8e609a2c159b5fcef17fab6cd1ea0"
FPS = data.FPS
DT = 1.0 / FPS
# Delay grid: 0 to 300 ms in 1/10 frame; first-order time constants: 1 ms to 1 s.
DELAYS = np.arange(0.0, 0.3 + 1e-9, DT / 10)
TAUS = np.geomspace(1e-3, 1.0, 121)


def xcorr_delay(u: np.ndarray, y: np.ndarray, max_lag: int = 15) -> float:
    """Delay [frames] of `y` behind `u` from the cross-correlation of their first differences, refined to a fraction
    of a frame by a parabola through the peak and its two neighbours."""
    du, dy = np.diff(u), np.diff(y)
    du, dy = du - du.mean(), dy - dy.mean()
    max_lag = min(max_lag, len(du) - 1)
    lags = np.arange(-max_lag, max_lag + 1)
    c = np.array([np.dot(du[max(0, -k) : len(du) - max(0, k)], dy[max(0, k) : len(dy) - max(0, -k)]) for k in lags])
    i = int(np.argmax(c))
    if i == 0 or i == len(c) - 1:
        return float(lags[i])
    a, b, d = c[i - 1], c[i], c[i + 1]
    den = a - 2 * b + d
    return float(lags[i] + (0.5 * (a - d) / den if den != 0 else 0.0))


def spectra(u: np.ndarray, y: np.ndarray):
    """One-sided spectra of a command and its response after removing the line through each signal's ends (so the
    transform sees no wrap-around step); the DC bin is excluded from every fit, which leaves a static offset free."""
    n = len(u)
    ramp = np.linspace(0.0, 1.0, n)
    u0 = u - (u[0] + (u[-1] - u[0]) * ramp)
    y0 = y - (y[0] + (y[-1] - y[0]) * ramp)
    f = np.fft.rfftfreq(n, DT)
    return f[1:], np.fft.rfft(u0)[1:], np.fft.rfft(y0)[1:]


def response(f: np.ndarray, delay: np.ndarray, tau: np.ndarray) -> np.ndarray:
    """Pure delay times a first-order lag, broadcast over (delay, tau, frequency)."""
    w = 2j * np.pi * f
    return np.exp(-w * delay[:, None, None]) / (1.0 + w * tau[None, :, None])


def sse_table(episodes: list[tuple[np.ndarray, np.ndarray]]) -> np.ndarray:
    """Per-episode squared error of the delay/lag model over the (delay, tau) grid: shape (episodes, delays, taus)."""
    out = np.empty((len(episodes), len(DELAYS), len(TAUS)))
    for k, (u, y) in enumerate(episodes):
        f, U, Y = spectra(u, y)
        # A delay has unit magnitude. Expand ||Y - D L U||² to avoid materializing
        # the entire delay × lag × frequency cube for each episode and joint.
        w = 2j * np.pi * f
        delay = np.exp(-DELAYS[:, None] * w)
        lagged = U / (1.0 + TAUS[:, None] * w)
        energy = np.vdot(Y, Y).real + np.sum(np.abs(lagged) ** 2, axis=1)
        out[k] = energy - 2 * ((delay * Y.conj()) @ lagged.T).real
        # Direct residuals preserve precision near a perfect fit.
        for i, j in zip(*np.nonzero(out[k] < 1e-8 * energy)):
            residual = Y - delay[i] * lagged[j]
            out[k, i, j] = np.vdot(residual, residual).real
    return out


def fit(table: np.ndarray, rows: np.ndarray | None = None) -> tuple[float, float]:
    t = table.sum(axis=0) if rows is None else table[rows].sum(axis=0)
    i, j = np.unravel_index(int(np.argmin(t)), t.shape)
    return float(DELAYS[i]), float(TAUS[j])


def sensitivity_correlation(episodes, delay: float, tau: float, joint=None) -> float:
    """Correlation of the model's sensitivities to delay and to tau over the commands' own spectra: near +-1 means the
    data move both parameters the same way, so only a combination of them is resolvable."""
    gd, gt = [], []
    for u, _ in episodes:
        f, U, _ = spectra(u, u)
        w = 2j * np.pi * f
        h = np.exp(-w * delay) / (1.0 + w * tau)
        gd.append(-w * h * U)
        gt.append(-w / (1.0 + w * tau) * h * U)
    a, b = np.concatenate(gd), np.concatenate(gt)
    norm = math.sqrt(np.vdot(a, a).real) * math.sqrt(np.vdot(b, b).real)
    if not 0 < norm < math.inf:
        raise LagError(joint, "zero or nonfinite sensitivity to delay or time constant")
    return float(np.vdot(a, b).real / norm)


class LagError(ValueError):
    """A calibration failure with enough context to locate the unusable signal."""

    def __init__(self, joint: str | None, reason: str):
        self.joint = joint
        super().__init__(reason)


def power_quantiles(episodes, joint=None) -> dict:
    """Frequencies below which 50, 90 and 99 % of the commands' (detrended) power lies, and the share above 5 Hz."""
    freqs, power = [], []
    for u, _ in episodes:
        f, U, _ = spectra(u, u)
        freqs.append(f)
        power.append(np.abs(U) ** 2)
    f, p = np.concatenate(freqs), np.concatenate(power)
    order = np.argsort(f)
    f, p = f[order], p[order]
    total = p.sum()
    if not 0 < total < math.inf:
        raise LagError(joint, "no usable detrended command power")
    c = np.cumsum(p) / total
    q = {f"f{int(100 * x)}_hz": float(f[np.searchsorted(c, x)]) for x in (0.5, 0.9, 0.99)}
    q["share_above_5hz"] = float(p[f > 5.0].sum() / total)
    return q


def bootstrap_intervals(table: np.ndarray, weights: np.ndarray, joint: str) -> dict:
    """Each row of weights is the same episode draw for every joint. A tied minimum is not a fit."""
    costs = weights @ table.reshape(len(table), -1)
    valid = np.isfinite(costs).all(axis=1) & ((costs == costs.min(axis=1, keepdims=True)).sum(axis=1) == 1)
    failed = np.flatnonzero(~valid).tolist()
    if valid.sum() < 2:
        raise LagError(joint, f"insufficient unique bootstrap fits, failed draws {failed}")
    best = costs[valid].argmin(axis=1)
    di, ti = np.unravel_index(best, table.shape[1:])
    d, tau = DELAYS[di], TAUS[ti]
    # Preserve delay/tau covariance. Adding the endpoints of marginal intervals loses it.
    return {
        "valid_draws": len(best),
        "failed_draws": failed,
        "delay_ci95_s": np.quantile(d, [0.025, 0.975]).tolist(),
        "tau_ci95_s": np.quantile(tau, [0.025, 0.975]).tolist(),
        "lag_ci95_s": np.quantile(d + tau, [0.025, 0.975]).tolist(),
    }


def checked_bytes(path: Path, expected: str) -> bytes:
    """Parse exactly the bytes we hashed, even if a path is replaced during scoring."""
    raw = path.read_bytes()
    if hashlib.sha256(raw).hexdigest() != expected:
        raise ValueError(f"{path.name}: SHA-256 differs from frozen input")
    return raw


def archive(raw: bytes, split: dict, ids: list[int], fields: tuple[str, ...]) -> dict:
    expected = {f"{key}_{e}.npy" for e in ids for key in fields}
    with zipfile.ZipFile(io.BytesIO(raw)) as bundle:
        names = bundle.namelist()
        if len(names) != len(set(names)):
            raise ValueError(f"duplicate NPZ member in {fields}")
        if set(names) != expected:
            raise ValueError(f"unexpected NPZ membership: {min(set(names) ^ expected)}")
        arrays = {}
        for e in ids:
            n = split["frames"][str(e)]
            for key in fields:
                name = f"{key}_{e}"
                with bundle.open(name + ".npy") as stream:
                    a = np.lib.format.read_array(stream, allow_pickle=False)
                    if stream.read(1):
                        raise ValueError(f"extra data in {name}")
                shape = (n,) if key == "t" else (n, len(data.ARM_JOINTS))
                if a.dtype.kind != "f" or a.shape != shape:
                    raise ValueError(f"{name}: expected finite float array {shape}")
                finite = np.isfinite(a)
                if not finite.all():
                    if "t" in fields and key in ("action", "state"):
                        # Report the first bad frame, then joint, in recording order.
                        frame, joint = divmod(int(finite.argmin()), len(data.ARM_JOINTS))
                        raise LagError(data.ARM_JOINTS[joint], f"{name}: nonfinite sample at frame {frame}")
                    raise ValueError(f"{name}: expected finite float array {shape}")
                arrays[name] = a
            if "t" in fields:
                data.check_episode(e, arrays[f"t_{e}"], np.arange(n), arrays[f"action_{e}"], arrays[f"state_{e}"])
    return arrays


def calibration(work: Path, split: dict) -> dict:
    try:
        raw = checked_bytes(work / "calibration.npz", split["sha256"]["calibration.npz"])
        return archive(raw, split, split["calibration"], ("t", "action", "state"))
    except LagError:
        raise
    except (ValueError, TypeError, OSError, KeyError, EOFError, zipfile.BadZipFile) as exc:
        # Shared clock, archive and pin errors apply to the whole fit.
        raise LagError(None, str(exc)) from exc


def fit_digest(cal: dict, ids: list[int]) -> str:
    """Bind the fit to its own inputs only, separately from band and test data."""
    h = hashlib.sha256()
    for e in ids:
        for key in ("action", "state"):
            a = np.ascontiguousarray(cal[f"{key}_{e}"], dtype="<f8")
            h.update(f"{key}:{e}:{len(a)}:".encode())
            h.update(a)
    return h.hexdigest()


def identify(work: Path, boot: int = 200, seed: int = 20261211) -> dict:
    split = data.read_split(work)
    cal = calibration(work, split)
    ids = data.FIT
    if type(boot) is not int or boot < 2:
        raise LagError(None, "bootstrap intervals require at least two draws")
    if type(seed) is not int or seed < 0:
        raise LagError(None, "invalid bootstrap seed")
    rng = np.random.default_rng(seed)
    resamples = rng.integers(0, len(ids), size=(boot, len(ids)))
    weights = np.stack([np.bincount(r, minlength=len(ids)) for r in resamples])
    joints = {}
    for j, name in enumerate(split["arm_joints"]):
        pairs = [(cal[f"action_{e}"][:, j], cal[f"state_{e}"][:, j]) for e in ids]
        power = power_quantiles(pairs, name)
        table = sse_table(pairs)
        costs = table.sum(axis=0)
        if not np.isfinite(costs).all() or np.count_nonzero(costs == costs.min()) != 1:
            raise LagError(name, "nonfinite or tied calibration fit")
        d, tau = fit(table)
        xc = np.array([xcorr_delay(u, y) for u, y in pairs]) * DT
        offset = np.concatenate([y - u for u, y in pairs])
        # Profile over tau (best delay at each tau): how much worse the fit gets as the lag grows.
        prof = costs.min(axis=0)
        joints[name] = {
            "delay_s": d,
            "tau_s": tau,
            "lag_s": d + tau,
            **bootstrap_intervals(table, weights, name),
            "xcorr_delay_s": {
                "median": float(np.median(xc)),
                "q10": float(np.quantile(xc, 0.1)),
                "q90": float(np.quantile(xc, 0.9)),
            },
            "tau_profile_rel": {
                f"{t:.4g}": float(p / prof.min()) if prof.min() else None for t, p in zip(TAUS[::10], prof[::10])
            },
            "sensitivity_corr_delay_tau": sensitivity_correlation(pairs, d, tau, name),
            "command_power": power,
            "state_minus_command_rad": {"mean": float(offset.mean()), "rms": float(np.sqrt((offset**2).mean()))},
        }
    result = {
        "fit_ids": ids,
        "fit_sha256": fit_digest(cal, ids),
        "calibration_episodes": len(ids),
        "bootstrap": boot,
        "seed": seed,
        "nyquist_hz": FPS / 2,
        "grid": {
            "delay_step_s": float(DELAYS[1]),
            "delay_max_s": float(DELAYS[-1]),
            "tau_min_s": float(TAUS[0]),
            "tau_max_s": float(TAUS[-1]),
        },
        "joints": joints,
    }
    result["lag_verdict"] = lag_verdict(result)
    return result


def read_series(
    path: Path, *, raw: bytes | None = None, split: dict | None = None, commands: bool = False
) -> dict[int, np.ndarray]:
    """Check the producer's declaration before reading 14 arm positions per frame."""
    # g1_teleop_data.write_commands names the axes. The Rust g1_arm_teleop replay fixes their order.
    expected = (
        f"# G1 arm commands (rad) at {FPS:g} fps; joints: " + " ".join(data.URDF_JOINTS)
        if commands
        else f"# simulated G1 arm joint positions (rad) at {FPS:g} fps: kitchen servo law, base welded"
    )
    lines = iter((path.read_bytes() if raw is None else raw).decode().splitlines())
    if next(lines, None) != expected:
        role = "command" if commands else "native prediction"
        raise ValueError(f"{path.name}:1: wrong {role} header (expected radians, {FPS:g} fps and fixed joint order)")
    out: dict[int, list] = {}
    current, count = None, 0
    for number, line in enumerate(lines, 2):
        line = line.strip()
        if line.startswith("#"):
            raise ValueError(f"{path.name}:{number}: unexpected additional replay header")
        if not line:
            continue
        parts = line.split()
        if parts[0] == "episode":
            if current is not None and len(out[current]) != count:
                raise ValueError(f"{path.name}: truncated episode {current}")
            if len(parts) != 3 or not all(s.isdecimal() for s in parts[1:]):
                raise ValueError(f"{path.name}:{number}: malformed episode header")
            current, count = map(int, parts[1:])
            if current in out or count < 2:
                raise ValueError(f"{path.name}: duplicate or short episode {current}")
            if split is not None and split["frames"].get(str(current)) != count:
                raise ValueError(f"{path.name}: frame count differs for episode {current}")
            out[current] = []
            continue
        if current is None or len(out[current]) >= count or len(parts) != len(data.ARM_JOINTS):
            raise ValueError(f"{path.name}:{number}: unexpected row or joint count in episode {current}")
        row = list(map(float, parts))
        if not all(map(math.isfinite, row)):
            raise ValueError(f"{path.name}:{number}: nonfinite values in episode {current}")
        out[current].append(row)
    if current is None or len(out[current]) != count:
        raise ValueError(f"{path.name}: missing or truncated episode {current}")
    if split is not None and list(out) != split["replay_calibration"] + split["heldout"]:
        raise ValueError(f"{path.name}: episode order or membership differs from replay schedule")
    return {e: np.asarray(rows) for e, rows in out.items()}


def lag_model(u: np.ndarray, delay: float, tau: float, offset: float) -> np.ndarray:
    """The identified response to a command: delay and first-order lag in the time domain at 30 fps (zero-order hold
    between frames, the delay interpolated linearly), started at rest on the first command, plus a static offset."""
    t = np.arange(len(u)) * DT
    ud = np.interp(t - delay, t, u)
    a = math.exp(-DT / tau) if tau > 0 else 0.0
    y = np.empty_like(u)
    y[0] = ud[0]
    for k in range(1, len(u)):
        y[k] = a * y[k - 1] + (1.0 - a) * ud[k]
    return y + offset


def lag_verdict(ident: dict, fps: float = FPS) -> dict:
    """Measure both readings of 'within one frame'. No prospective rule has been approved.

    Use the calibration report alone. In particular, neither the fitted model's held-out
    error nor the text of an earlier note can settle the interpretation of the interval.
    """

    def finite(x):
        # JSON integers may exceed the range convertible to a float.
        return type(x) in (float, int) and -sys.float_info.max <= x <= sys.float_info.max

    def compare_frame(seconds):
        # Report equality separately. Neither inclusivity nor a decision statistic is assumed.
        return "below" if seconds < DT else "above" if seconds > DT else "equal"

    if not isinstance(ident, dict):
        raise LagError(None, "missing calibration")
    if not finite(fps) or fps <= 0 or fps != FPS or ident.get("nyquist_hz") != fps / 2:
        raise LagError(None, "invalid G1 sampling clock")
    budget, seed = ident.get("bootstrap"), ident.get("seed")
    if type(budget) is not int or budget < 2 or type(seed) is not int or seed < 0:
        raise LagError(None, "invalid bootstrap budget or seed")
    episodes = len(data.FIT) if "fit_ids" in ident else len(data.CALIBRATION)
    if ident.get("calibration_episodes") != episodes or ("fit_ids" in ident and ident["fit_ids"] != data.FIT):
        raise LagError(None, "wrong fit cohort")
    rows = ident.get("joints")
    if not isinstance(rows, dict) or set(rows) != set(data.ARM_JOINTS):
        missing = next((j for j in data.ARM_JOINTS if not isinstance(rows, dict) or j not in rows), None)
        raise LagError(missing, "expected the fourteen G1 arm joints")
    observed = {}
    for name in data.ARM_JOINTS:
        row = rows[name]
        if not isinstance(row, dict):
            raise LagError(name, "missing joint calibration")
        d, tau, lag = (row.get(k) for k in ("delay_s", "tau_s", "lag_s"))
        if not (
            all(map(finite, (d, tau, lag)))
            and 0 <= d <= DELAYS[-1]
            and TAUS[0] <= tau <= TAUS[-1]
            and math.isclose(d + tau, lag, rel_tol=1e-12)
        ):
            raise LagError(name, "invalid effective lag fit in seconds")
        bounds = row.get("lag_ci95_s")
        if not (
            isinstance(bounds, list)
            and len(bounds) == 2
            and all(map(finite, bounds))
            and 0 <= bounds[0] <= bounds[1] <= DELAYS[-1] + TAUS[-1]
        ):
            raise LagError(name, "invalid lag_ci95_s bounds")
        power = row.get("command_power")
        if not isinstance(power, dict) or not finite(power.get("f90_hz")) or not 0 < power["f90_hz"] <= fps / 2:
            raise LagError(name, "no usable command spectrum")
        valid, failed = row.get("valid_draws"), row.get("failed_draws")
        # Historical fits did not retain the actual draw counts. Never impute the requested budget.
        if "fit_ids" in ident and ("valid_draws" not in row or "failed_draws" not in row):
            raise LagError(name, "independent fits require bootstrap draw counts")
        if ("valid_draws" in row or "failed_draws" in row) and not (
            type(valid) is int
            and 2 <= valid <= budget
            and isinstance(failed, list)
            and len(failed) == budget - valid
            and all(type(i) is int and 0 <= i < budget for i in failed)
            and len(set(failed)) == len(failed)
        ):
            raise LagError(name, "invalid bootstrap draw accounting")
        lo, hi = bounds
        width, distance = hi - lo, max(abs(lag - lo), abs(hi - lag))
        observed[name] = {
            "estimate_s": lag,
            "interval_s": bounds,
            "valid_draws": valid,
            "failed_draws": failed,
            "width_s": width,
            "width_frames": width * fps,
            "width_vs_frame": compare_frame(width),
            "max_distance_s": distance,
            "max_distance_frames": distance * fps,
            "max_distance_vs_frame": compare_frame(distance),
        }
    return {
        "status": "unresolved",
        "reason": "No predeclared one-frame decision rule",
        "decision_rule": None,
        "scope": "Calibration-only effective lag d + tau. Delay and servo bandwidth remain unidentified.",
        "fallback": "No Unitree MuJoCo actuator parameter comparison performed.",
        "fps": fps,
        "frame_s": DT,
        "fit_episodes": episodes,
        "requested_draws": budget,
        "seed": seed,
        "widest_joint": max(observed, key=lambda j: observed[j]["width_s"]),
        "farthest_joint": max(observed, key=lambda j: observed[j]["max_distance_s"]),
        "joints": observed,
    }


def lag_summary(verdict: dict) -> str:
    w, e = verdict["widest_joint"], verdict["farthest_joint"]
    rows = verdict["joints"]
    counts = [j["valid_draws"] for j in rows.values()]
    valid = "unknown" if None in counts else str(min(counts))
    return (
        f"Effective lag {verdict['status']}. {verdict['reason']}. "
        f"Largest interval width {w} {rows[w]['width_frames']} frames, "
        f"largest endpoint distance {e} {rows[e]['max_distance_frames']} frames. "
        f"One frame is {verdict['frame_s']:.9g} s at {verdict['fps']:g} fps. "
        f"Bootstrap seed {verdict['seed']}, minimum valid draws {valid} of {verdict['requested_draws']}. "
        f"{verdict['scope']} {verdict['fallback']}"
    )


def checked_fit_verdict(ident: dict, split: dict, cal: dict) -> dict:
    """Require the same independent fit and draw evidence at freeze and at score."""
    verdict = lag_verdict(ident, split["fps"])
    if ident.get("fit_ids") != data.FIT or ident.get("fit_sha256") != fit_digest(cal, data.FIT):
        raise LagError(None, "identification does not match the independent fit cohort")
    if ident.get("lag_verdict") != verdict:
        raise LagError(None, "lag verdict disagrees with calibration")
    return verdict


def freeze(work: Path, identify_json: Path, kitchen: Path, out: Path) -> dict:
    """Write the identified model's held-out predictions next to the kitchen replay's, and hash both. Reads commands
    and the calibration fit only: the sealed held-out states stay closed."""
    split = data.read_split(work)
    raw_ident = identify_json.read_bytes()
    ident = data.parse_json(raw_ident)
    verdict = checked_fit_verdict(ident, split, calibration(work, split))
    commands = replay_commands(work, split)
    raw_kitchen = kitchen.read_bytes()
    read_series(kitchen, raw=raw_kitchen, split=split)
    names = split["arm_joints"]
    model = {}
    for e in split["replay_calibration"] + split["heldout"]:
        u = commands[e]
        model[e] = np.stack(
            [
                lag_model(
                    u[:, j],
                    ident["joints"][n]["delay_s"],
                    ident["joints"][n]["tau_s"],
                    ident["joints"][n]["state_minus_command_rad"]["mean"],
                )
                for j, n in enumerate(names)
            ],
            axis=1,
        )
    if not all(np.isfinite(m).all() for m in model.values()):
        raise ValueError("nonfinite identified predictions")
    note = identifiability_note(ident)
    with out.open("xb") as stream:
        np.savez_compressed(stream, **{f"model_{e}": m for e, m in model.items()})
    return {
        "version": 2,
        "kitchen_predictions": str(kitchen.resolve()),
        "kitchen_sha256": hashlib.sha256(raw_kitchen).hexdigest(),
        "identified_predictions": str(out.resolve()),
        "identified_sha256": data.sha256(out),
        "identify_sha256": hashlib.sha256(raw_ident).hexdigest(),
        "heldout_states_sha256": split["sha256"]["heldout_states.npz"],
        "split": split,
        "identifiability_note": note,
        "lag_verdict": verdict,
        "identify": ident,
    }


def identifiability_note(ident: dict) -> list[str]:
    """ADR-GROUND-04's question for this dataset, answered from the calibration split's own numbers."""
    verdict = lag_verdict(ident)
    j = ident["joints"].values()
    f90 = [r["command_power"]["f90_hz"] for r in j]
    f99 = [r["command_power"]["f99_hz"] for r in j]
    hi = max(r["command_power"]["share_above_5hz"] for r in j)
    rho = [r["sensitivity_corr_delay_tau"] for r in j]
    lag = [1e3 * r["lag_s"] for r in j]
    width = [1e3 * (r["lag_ci95_s"][1] - r["lag_ci95_s"][0]) for r in j]
    pure = [r["tau_profile_rel"][f"{TAUS[0]:.4g}"] for r in j]
    off = max(abs(r["state_minus_command_rad"]["mean"]) for r in j)
    return [
        (
            f"The recorded command samples the teleoperation stream at {FPS:.0f} fps. "
            f"The Nyquist limit is {FPS / 2:.0f} Hz."
        ),
        (
            f"90 % of each joint's command power lies below {min(f90):.2f}-{max(f90):.2f} Hz and "
            f"99 % below {min(f99):.2f}-{max(f99):.2f} Hz. At most {100 * hi:.3f} % lies above 5 Hz."
        ),
        (
            "At low frequencies a pure delay d and first-order lag tau have similar phase shifts. "
            f"Their sensitivities correlate at {min(rho):.2f}-{max(rho):.2f}. "
            "The fit cannot establish a servo bandwidth."
        ),
        (
            f"Effective lag d + tau ranges from {min(lag):.2f} to {max(lag):.2f} ms. "
            f"Episode-bootstrap 95 % interval widths range from {min(width):.2f} to {max(width):.2f} ms. "
            f"One frame lasts {1e3 * DT:.3f} ms."
        ),
        lag_summary(verdict),
        (
            f"A pure-delay model (tau -> 0) fits {100 * (min(pure) - 1):.0f}-{100 * (max(pure) - 1):.0f} % worse in "
            "squared error than the best delay-and-lag pair."
            if None not in pure
            else "A zero residual makes the relative error profile undefined."
        ),
        f"Static offset (state - command) is at most {off:.4f} rad per joint on average.",
        (
            "The data lack torques, currents, velocities, unit identifiers, firmware and recording dates. "
            "They cannot identify PD gains, torque limits, friction, motor parameters or between-unit variation. "
            "The split uses contiguous episode blocks."
        ),
    ]


def overshoot(u: np.ndarray, y: np.ndarray, prominence: float = 0.05, window: int = 15, after: int = 30):
    """Overshoot at each command turning point (a local extremum standing `prominence` rad above its surroundings
    within +-`window` frames): how far the response goes past the command's extreme within `after` frames."""
    out = []
    for k in range(window, len(u) - after):
        seg = u[k - window : k + window + 1]
        for s in (1.0, -1.0):
            ss = s * seg
            if int(np.argmax(ss)) == window and ss[window] - ss.min() >= prominence:
                out.append(float((s * y[k : k + after + 1]).max() - s * u[k]))
    return out


def rms(x: np.ndarray) -> float:
    return float(np.sqrt(np.mean(np.square(x))))


def replay_commands(work: Path, split: dict) -> dict:
    path = work / "replay_commands.txt"
    return read_series(path, raw=checked_bytes(path, split["sha256"][path.name]), split=split, commands=True)


def encode(obj: dict) -> bytes:
    return (json.dumps(obj, indent=1, sort_keys=True, allow_nan=False) + "\n").encode()


def score(
    work: Path,
    frozen: dict | Path,
    frozen_sha: dict,
    *,
    record_sha256: str = V1_SHA256,
    prediction_dir: Path | None = None,
) -> dict:
    """Authenticate the experiment and both predictors before opening the sealed states."""
    raw = frozen.read_bytes() if isinstance(frozen, Path) else encode(frozen)
    if hashlib.sha256(raw).hexdigest() != record_sha256:
        raise ValueError("record SHA-256 differs from pre-score pin")
    frozen = data.parse_json(raw)
    legacy = record_sha256 == V1_SHA256
    split = data.read_split(work)
    if not legacy and frozen.get("version") != 2:
        raise ValueError("expected version 2 with independent fit IDs")
    if not legacy and set(frozen["split"]) != set(split):
        raise ValueError("frozen split fields differ")
    for field, value in frozen["split"].items():
        if split.get(field) != value:
            raise ValueError(f"split.{field} differs from frozen record")
    if frozen["heldout_states_sha256"] != split["sha256"]["heldout_states.npz"]:
        raise ValueError("held-out state pin disagrees with split")
    predictions = {}
    for key in ("kitchen", "identified"):
        if frozen_sha[key] != frozen[f"{key}_sha256"]:
            raise ValueError(f"{key} prediction pin disagrees with record")
        path = Path(frozen[f"{key}_predictions"])
        if prediction_dir is not None:
            path = prediction_dir / path.name
        predictions[key] = checked_bytes(path, frozen_sha[key])
    commands = replay_commands(work, split)
    kitchen = read_series(Path(frozen["kitchen_predictions"]), raw=predictions["kitchen"], split=split)
    ident = archive(predictions["identified"], split, list(commands), ("model",))
    cal = calibration(work, split)
    fit_ids = split["calibration"] if legacy else data.FIT
    if legacy:
        # Only the pinned historical record predates draw counts and stored verdicts.
        verdict = lag_verdict(frozen["identify"], split["fps"])
    else:
        verdict = checked_fit_verdict(frozen.get("identify"), split, cal)
        if frozen.get("lag_verdict") != verdict:
            raise LagError(None, "frozen lag verdict disagrees with calibration")
    held = archive(
        checked_bytes(work / "heldout_states.npz", frozen["heldout_states_sha256"]), split, split["heldout"], ("state",)
    )
    result = metrics(split, commands, kitchen, ident, held, cal, fit_ids, frozen_sha, record_sha256)
    result["lag_verdict"] = verdict
    return result


def metrics(split, commands, kitchen, ident, held, cal, fit_ids, frozen_sha, record_sha256):
    names = split["arm_joints"]
    states = {e: held[f"state_{e}"] for e in split["heldout"]}
    states.update({e: cal[f"state_{e}"] for e in split["replay_calibration"]})
    predictors = {
        "kitchen_servo_law": lambda e: kitchen[e],
        "identified_delay_lag": lambda e: ident[f"model_{e}"],
        "command_as_state": lambda e: commands[e],
    }
    level = 0.9
    joints = {}
    for j, name in enumerate(names):
        row = {}
        meas_lag = [xcorr_delay(commands[e][:, j], states[e][:, j]) * DT for e in split["heldout"]]
        meas_over = [x for e in split["heldout"] for x in overshoot(commands[e][:, j], states[e][:, j])]
        row["measured"] = {
            "lag_s_median": float(np.median(meas_lag)),
            "overshoot_rad_median": float(np.median(meas_over)) if meas_over else None,
            "overshoot_events": len(meas_over),
        }
        for pname, pred in predictors.items():
            per_ep = {e: rms(pred(e)[:, j] - states[e][:, j]) for e in split["heldout"] + split["replay_calibration"]}
            held_err = np.concatenate([pred(e)[:, j] - states[e][:, j] for e in split["heldout"]])
            cal_scores = np.sort([per_ep[e] for e in split["replay_calibration"]])
            n = len(cal_scores)
            rank = math.ceil((n + 1) * level)
            q = float(cal_scores[rank - 1])
            hits = sum(per_ep[e] <= q for e in split["heldout"])
            lags = [xcorr_delay(commands[e][:, j], pred(e)[:, j]) * DT for e in split["heldout"]]
            over = [x for e in split["heldout"] for x in overshoot(commands[e][:, j], pred(e)[:, j])]
            row[pname] = {
                "rms_error_rad": rms(held_err),
                "max_abs_error_rad": float(np.abs(held_err).max()),
                "lag_s_median": float(np.median(lags)),
                "lag_error_s": float(np.median(lags) - np.median(meas_lag)),
                "overshoot_rad_median": float(np.median(over)) if over else None,
                "overshoot_events": len(over),
                "conformal": {
                    "level": level,
                    "calibration_episodes": n,
                    "episode_rms_bound_rad": q,
                    "rank": rank,
                    "covered_episodes": hits,
                    "heldout_episodes": len(split["heldout"]),
                    "heldout_coverage": hits / len(split["heldout"]),
                },
            }
        joints[name] = row
    band, test = set(split["replay_calibration"]), set(split["heldout"])
    # Numeric replay is separate from the disposition of the lag stop rule.
    return {
        "status": "Scored",
        "reality": "no-claim",
        "record_sha256": record_sha256,
        "cohort": {
            "fit_ids": fit_ids,
            "fit_band_overlap": len(set(fit_ids) & band),
            "fit_test_overlap": len(set(fit_ids) & test),
            "band_test_overlap": len(band & test),
            "heldout_frames": sum(split["frames"][str(e)] for e in test),
        },
        "dataset": split["dataset"],
        "license": split["license"],
        "predictions_sha256": {
            "kitchen_servo_law": frozen_sha["kitchen"],
            "identified_delay_lag": frozen_sha["identified"],
        },
        "heldout_states_sha256": split["sha256"]["heldout_states.npz"],
        "metrics": "rms_error_rad and max_abs_error_rad of predicted minus measured joint position over every held-out "
        "frame; lag_s_median: median over episodes of the cross-correlation delay of the response's velocity "
        "behind the command's; overshoot_rad_median: median excursion past each command turning point "
        "(negative: the response stops short). The band uses ranked episode RMS. Coverage is descriptive "
        "for contiguous episodes. A fit/band overlap uses training residuals for the identified model.",
        "heldout_episodes": split["heldout"],
        "replay_calibration_episodes": split["replay_calibration"],
        "joints": joints,
    }


def main(argv: list[str]) -> int:
    ap = argparse.ArgumentParser(description=__doc__.split("\n\n")[0])
    sub = ap.add_subparsers(dest="cmd", required=True)
    i = sub.add_parser("identify")
    i.add_argument("--work", type=Path, required=True)
    i.add_argument("--out", type=Path, required=True)
    i.add_argument("--bootstrap", type=int, default=200)
    f = sub.add_parser("freeze")
    f.add_argument("--work", type=Path, required=True)
    f.add_argument("--identify", type=Path, required=True)
    f.add_argument("--kitchen", type=Path, required=True)
    f.add_argument("--out", type=Path, required=True)
    f.add_argument("--record", type=Path, required=True)
    s = sub.add_parser("score")
    s.add_argument("--work", type=Path, required=True)
    s.add_argument("--record", type=Path, required=True)
    s.add_argument("--record-sha256", default=V1_SHA256, help="pre-score pin (defaults to the c41688ac record)")
    s.add_argument("--prediction-dir", type=Path, help="relocate both prediction files without modifying the record")
    s.add_argument("--kitchen-sha256", required=True)
    s.add_argument("--identified-sha256", required=True)
    s.add_argument("--out", type=Path, required=True)
    a = ap.parse_args(argv)
    if a.cmd == "freeze":
        if a.record.exists() or a.record.resolve() == a.out.resolve():
            raise ValueError("use fresh, distinct prediction and record paths")
        record = freeze(a.work, a.identify, a.kitchen, a.out)
        with a.record.open("xb") as stream:
            stream.write(encode(record))
        print(
            json.dumps(
                {
                    "record_sha256": data.sha256(a.record),
                    "kitchen_sha256": record["kitchen_sha256"],
                    "identified_sha256": record["identified_sha256"],
                    "lag_summary": lag_summary(record["lag_verdict"]),
                }
            )
        )
        return 0
    if a.cmd == "score":
        result = score(
            a.work,
            a.record,
            {"kitchen": a.kitchen_sha256, "identified": a.identified_sha256},
            record_sha256=a.record_sha256,
            prediction_dir=a.prediction_dir,
        )
        payload = encode(result)
        with a.out.open("xb") as stream:
            stream.write(payload)
        print(
            f"record {result['record_sha256']}  held-out {len(result['heldout_episodes'])} episodes "
            f"{result['cohort']['heldout_frames']} frames  fit/band overlap {result['cohort']['fit_band_overlap']}"
        )
        print(lag_summary(result["lag_verdict"]))
        for name, r in result["joints"].items():
            k, m = r["kitchen_servo_law"], r["identified_delay_lag"]
            print(
                f"{name:22s} kitchen rms {k['rms_error_rad']:.4f} lag {1e3 * k['lag_s_median']:6.1f} ms  "
                f"identified rms {m['rms_error_rad']:.4f} lag {1e3 * m['lag_s_median']:6.1f} ms  "
                f"measured lag {1e3 * r['measured']['lag_s_median']:6.1f} ms  "
                f"command-as-state rms {r['command_as_state']['rms_error_rad']:.4f}  "
                f"band90 kitchen {k['conformal']['episode_rms_bound_rad']:.4f} cov {k['conformal']['heldout_coverage']:.2f}"
            )
        return 0
    if a.cmd == "identify":
        result = identify(a.work, a.bootstrap)
        payload = encode(result)
        with a.out.open("xb") as stream:
            stream.write(payload)
        print(lag_summary(result["lag_verdict"]))
        for name, r in result["joints"].items():
            print(
                f"{name:22s} delay {1e3 * r['delay_s']:6.1f} ms [{1e3 * r['delay_ci95_s'][0]:.1f},"
                f"{1e3 * r['delay_ci95_s'][1]:.1f}]  tau {1e3 * r['tau_s']:7.1f} ms [{1e3 * r['tau_ci95_s'][0]:.1f},"
                f"{1e3 * r['tau_ci95_s'][1]:.1f}]  lag {1e3 * r['lag_s']:6.1f}  xcorr {1e3 * r['xcorr_delay_s']['median']:6.1f}"
                f"  rho {r['sensitivity_corr_delay_tau']:+.3f}  f90 {r['command_power']['f90_hz']:.2f} Hz"
                f"  >5Hz {100 * r['command_power']['share_above_5hz']:.3f}%  offset {r['state_minus_command_rad']['mean']:+.4f}"
            )
    return 0


if __name__ == "__main__":
    try:
        sys.exit(main(sys.argv[1:]))
    except LagError as exc:
        sys.exit(json.dumps({"status": "invalid", "stage": sys.argv[1], "joint": exc.joint, "reason": str(exc)}))
    except (ValueError, TypeError, OSError, KeyError, EOFError, zipfile.BadZipFile) as exc:
        sys.exit(f"G1 teleoperation: {exc}")
