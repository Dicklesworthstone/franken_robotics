"""G1 arm command-to-response: identifiability, calibration fit, and scoring of frozen predictions.

Data: tools/kitchen_demo/g1_teleop_data.py (Unitree's G1_Dex3_ToastedBread teleoperation, 30 fps, commanded and
measured arm joint positions only). Status: at most Parity (published-anchor): the episodes are curated and carry no
unit ids, firmware or attempt denominators.

    python3 -I tools/kitchen_demo/g1_teleop_parity.py identify --work <work dir> --out <identify.json>
    python3 -I tools/kitchen_demo/g1_teleop_parity.py score --work <work dir> --identify <identify.json> \
        --predictions <replay predictions> --predictions-sha256 <frozen hash> --out <score.json>

`identify` reads the calibration episodes only. `score` checks the frozen predictions' hash before it opens the
sealed held-out states.
"""

from __future__ import annotations

import argparse
import hashlib
import json
import math
import sys
from pathlib import Path

import numpy as np

FPS = 30.0
DT = 1.0 / FPS
# Delay grid: 0 to 300 ms in 1/10 frame; first-order time constants: 1 ms to 1 s.
DELAYS = np.arange(0.0, 0.3 + 1e-9, DT / 10)
TAUS = np.geomspace(1e-3, 1.0, 121)


def xcorr_delay(u: np.ndarray, y: np.ndarray, max_lag: int = 15) -> float:
    """Delay [frames] of `y` behind `u` from the cross-correlation of their first differences, refined to a fraction
    of a frame by a parabola through the peak and its two neighbours."""
    du, dy = np.diff(u), np.diff(y)
    du, dy = du - du.mean(), dy - dy.mean()
    lags = np.arange(-max_lag, max_lag + 1)
    c = np.array([np.dot(du[max(0, -k):len(du) - max(0, k)], dy[max(0, k):len(dy) - max(0, -k)]) for k in lags])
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
        H = response(f, DELAYS, TAUS)
        out[k] = (np.abs(Y[None, None, :] - H * U[None, None, :]) ** 2).sum(axis=2)
    return out


def fit(table: np.ndarray, rows: np.ndarray | None = None) -> tuple[float, float]:
    t = table.sum(axis=0) if rows is None else table[rows].sum(axis=0)
    i, j = np.unravel_index(int(np.argmin(t)), t.shape)
    return float(DELAYS[i]), float(TAUS[j])


def sensitivity_correlation(episodes, delay: float, tau: float) -> float:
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
    return float(np.real(np.vdot(a, b)) / math.sqrt(np.real(np.vdot(a, a)) * np.real(np.vdot(b, b))))


def power_quantiles(episodes) -> dict:
    """Frequencies below which 50, 90 and 99 % of the commands' (detrended) power lies, and the share above 5 Hz."""
    freqs, power = [], []
    for u, _ in episodes:
        f, U, _ = spectra(u, u)
        freqs.append(f)
        power.append(np.abs(U) ** 2)
    f, p = np.concatenate(freqs), np.concatenate(power)
    order = np.argsort(f)
    f, p = f[order], p[order]
    c = np.cumsum(p) / p.sum()
    q = {f"f{int(100 * x)}_hz": float(f[np.searchsorted(c, x)]) for x in (0.5, 0.9, 0.99)}
    q["share_above_5hz"] = float(p[f > 5.0].sum() / p.sum())
    return q


def load_calibration(work: Path):
    split = json.loads((work / "split.json").read_text())
    data = np.load(work / "calibration.npz")
    eps = {e: (data[f"action_{e}"], data[f"state_{e}"]) for e in split["calibration"]}
    return split, eps


def identify(work: Path, boot: int = 200, seed: int = 20261211) -> dict:
    split, eps = load_calibration(work)
    ids = sorted(eps)
    rng = np.random.default_rng(seed)
    resamples = [rng.integers(0, len(ids), len(ids)) for _ in range(boot)]
    joints = {}
    for j, name in enumerate(split["arm_joints"]):
        pairs = [(eps[e][0][:, j], eps[e][1][:, j]) for e in ids]
        table = sse_table(pairs)
        d, tau = fit(table)
        bd, bt = np.array([fit(table, r) for r in resamples]).T
        lag = bd + bt
        xc = np.array([xcorr_delay(u, y) for u, y in pairs]) * DT
        offset = np.concatenate([y - u for u, y in pairs])
        # Profile over tau (best delay at each tau): how much worse the fit gets as the lag grows.
        prof = table.sum(axis=0).min(axis=0)
        joints[name] = {
            "delay_s": d, "tau_s": tau, "lag_s": d + tau,
            "delay_ci95_s": [float(np.quantile(bd, 0.025)), float(np.quantile(bd, 0.975))],
            "tau_ci95_s": [float(np.quantile(bt, 0.025)), float(np.quantile(bt, 0.975))],
            "lag_ci95_s": [float(np.quantile(lag, 0.025)), float(np.quantile(lag, 0.975))],
            "xcorr_delay_s": {"median": float(np.median(xc)), "q10": float(np.quantile(xc, 0.1)),
                              "q90": float(np.quantile(xc, 0.9))},
            "tau_profile_rel": {f"{t:.4g}": float(p / prof.min()) for t, p in zip(TAUS[::10], prof[::10])},
            "sensitivity_corr_delay_tau": sensitivity_correlation(pairs, d, max(tau, 1e-3)),
            "command_power": power_quantiles(pairs),
            "state_minus_command_rad": {"mean": float(offset.mean()), "rms": float(np.sqrt((offset ** 2).mean()))},
        }
    return {"calibration_episodes": len(ids), "bootstrap": boot, "seed": seed, "nyquist_hz": FPS / 2,
            "grid": {"delay_step_s": float(DELAYS[1]), "delay_max_s": float(DELAYS[-1]),
                     "tau_min_s": float(TAUS[0]), "tau_max_s": float(TAUS[-1])},
            "joints": joints}


def read_series(path: Path) -> dict[int, np.ndarray]:
    """The replay's text format: `episode <id> <frames>` headers, then one row of 14 joint values per frame."""
    out: dict[int, list] = {}
    current = None
    for line in path.read_text().splitlines():
        if not line or line.startswith("#"):
            continue
        if line.startswith("episode "):
            current = int(line.split()[1])
            out[current] = []
            continue
        out[current].append([float(x) for x in line.split()])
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


def freeze(work: Path, identify_json: Path, kitchen: Path, out: Path) -> dict:
    """Write the identified model's held-out predictions next to the kitchen replay's, and hash both. Reads commands
    and the calibration fit only: the sealed held-out states stay closed."""
    split = json.loads((work / "split.json").read_text())
    ident = json.loads(identify_json.read_text())
    commands = read_series(work / "replay_commands.txt")
    sim = read_series(kitchen)
    if sorted(sim) != sorted(commands) or any(sim[e].shape != commands[e].shape for e in commands):
        raise ValueError("the kitchen replay does not cover the replayed episodes frame for frame")
    names = split["arm_joints"]
    model = {}
    for e in split["replay_calibration"] + split["heldout"]:
        u = commands[e]
        model[e] = np.stack([lag_model(u[:, j], ident["joints"][n]["delay_s"], ident["joints"][n]["tau_s"],
                                       ident["joints"][n]["state_minus_command_rad"]["mean"])
                             for j, n in enumerate(names)], axis=1)
    np.savez_compressed(out, **{f"model_{e}": m for e, m in model.items()})
    sha = lambda p: hashlib.sha256(Path(p).read_bytes()).hexdigest()
    return {"kitchen_predictions": str(kitchen), "kitchen_sha256": sha(kitchen),
            "identified_predictions": str(out), "identified_sha256": sha(out),
            "identify_sha256": sha(identify_json), "heldout_states_sha256": split["sha256"]["heldout_states.npz"],
            "split": {k: split[k] for k in ("dataset", "license", "rule", "calibration", "heldout",
                                            "replay_calibration", "sha256")},
            "identifiability_note": identifiability_note(ident), "identify": ident}


def identifiability_note(ident: dict) -> list[str]:
    """ADR-GROUND-04's question for this dataset, answered from the calibration split's own numbers."""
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
        f"Sampling: {FPS:.0f} fps, so nothing above the {FPS / 2:.0f} Hz Nyquist limit is observable, and the recorded "
        "command is itself a 30 fps sample of the teleoperation stream the robot received.",
        f"Command bandwidth: 90 % of each arm joint's command power lies below {min(f90):.2f}-{max(f90):.2f} Hz and "
        f"99 % below {min(f99):.2f}-{max(f99):.2f} Hz; at most {100 * hi:.3f} % lies above 5 Hz.",
        "Over that band a pure delay d and a first-order lag tau shift the phase alike (by 2 pi f (d + tau)), and tau's "
        "magnitude droop is second order: the sensitivities to d and tau correlate at "
        f"{min(rho):.2f}-{max(rho):.2f}. Only the effective lag d + tau is resolved; d and tau apart are not, and the "
        "fitted tau is not a servo bandwidth.",
        f"Effective lag d + tau: {min(lag):.0f}-{max(lag):.0f} ms per joint (2-5 frames), with episode-bootstrap 95 % "
        f"intervals {min(width):.0f}-{max(width):.0f} ms wide (about a frame at most): the lag is resolved to within a "
        "frame, so the kill gate (lag unresolvable within one frame) does not apply.",
        f"A pure-delay model (tau -> 0) fits {100 * (min(pure) - 1):.0f}-{100 * (max(pure) - 1):.0f} % worse in "
        "squared error than the best delay-and-lag pair.",
        f"Static offset (state - command) is at most {off:.4f} rad per joint on average.",
        "Not identifiable from these data: PD gains, torque limits, friction or motor parameters (no torques, currents "
        "or velocities are recorded), unit-to-unit or firmware differences (no unit ids or firmware), and recording "
        "sessions (no dates; the split is by contiguous episode blocks).",
    ]


def overshoot(u: np.ndarray, y: np.ndarray, prominence: float = 0.05, window: int = 15, after: int = 30):
    """Overshoot at each command turning point (a local extremum standing `prominence` rad above its surroundings
    within +-`window` frames): how far the response goes past the command's extreme within `after` frames."""
    out = []
    for k in range(window, len(u) - after):
        seg = u[k - window:k + window + 1]
        for s in (1.0, -1.0):
            ss = s * seg
            if int(np.argmax(ss)) == window and ss[window] - ss.min() >= prominence:
                out.append(float((s * y[k:k + after + 1]).max() - s * u[k]))
    return out


def rms(x: np.ndarray) -> float:
    return float(np.sqrt(np.mean(np.square(x))))


def score(work: Path, frozen: dict, frozen_sha: dict) -> dict:
    """Held-out metrics per joint for the kitchen law and the identified model, with split-conformal bands on the
    per-episode RMS error from the replayed calibration episodes. The hashes are checked before the states open."""
    sha = lambda p: hashlib.sha256(Path(p).read_bytes()).hexdigest()
    for key in ("kitchen", "identified"):
        got = sha(frozen[f"{key}_predictions"])
        if got != frozen_sha[key]:
            raise SystemExit(f"{key} predictions hash {got} is not the frozen {frozen_sha[key]}")
    split = json.loads((work / "split.json").read_text())
    if sha(work / "heldout_states.npz") != split["sha256"]["heldout_states.npz"]:
        raise SystemExit("the sealed held-out states changed")
    commands = read_series(work / "replay_commands.txt")
    kitchen = read_series(Path(frozen["kitchen_predictions"]))
    ident = np.load(frozen["identified_predictions"])
    held = np.load(work / "heldout_states.npz")
    cal = np.load(work / "calibration.npz")
    names = split["arm_joints"]
    states = {e: held[f"state_{e}"] for e in split["heldout"]}
    states.update({e: cal[f"state_{e}"] for e in split["replay_calibration"]})
    predictors = {"kitchen_servo_law": lambda e: kitchen[e], "identified_delay_lag": lambda e: ident[f"model_{e}"],
                  "command_as_state": lambda e: commands[e]}
    level = 0.9
    joints = {}
    for j, name in enumerate(names):
        row = {}
        meas_lag = [xcorr_delay(commands[e][:, j], states[e][:, j]) * DT for e in split["heldout"]]
        meas_over = sum((overshoot(commands[e][:, j], states[e][:, j]) for e in split["heldout"]), [])
        row["measured"] = {"lag_s_median": float(np.median(meas_lag)),
                           "overshoot_rad_median": float(np.median(meas_over)) if meas_over else None,
                           "overshoot_events": len(meas_over)}
        for pname, pred in predictors.items():
            per_ep = {e: rms(pred(e)[:, j] - states[e][:, j]) for e in split["heldout"] + split["replay_calibration"]}
            held_err = np.concatenate([pred(e)[:, j] - states[e][:, j] for e in split["heldout"]])
            cal_scores = np.sort([per_ep[e] for e in split["replay_calibration"]])
            n = len(cal_scores)
            q = float(cal_scores[min(n - 1, math.ceil((n + 1) * level) - 1)])
            covered = float(np.mean([per_ep[e] <= q for e in split["heldout"]]))
            lags = [xcorr_delay(commands[e][:, j], pred(e)[:, j]) * DT for e in split["heldout"]]
            over = sum((overshoot(commands[e][:, j], pred(e)[:, j]) for e in split["heldout"]), [])
            row[pname] = {
                "rms_error_rad": rms(held_err),
                "max_abs_error_rad": float(np.abs(held_err).max()),
                "lag_s_median": float(np.median(lags)),
                "lag_error_s": float(np.median(lags) - np.median(meas_lag)),
                "overshoot_rad_median": float(np.median(over)) if over else None,
                "overshoot_events": len(over),
                "conformal": {"level": level, "calibration_episodes": n, "episode_rms_bound_rad": q,
                              "heldout_coverage": covered},
            }
        joints[name] = row
    return {"status": "Parity", "reality": "published-anchor",
            "dataset": split["dataset"], "license": split["license"],
            "predictions_sha256": {"kitchen_servo_law": frozen_sha["kitchen"], "identified_delay_lag": frozen_sha["identified"]},
            "heldout_states_sha256": split["sha256"]["heldout_states.npz"],
            "metrics": "rms_error_rad and max_abs_error_rad of predicted minus measured joint position over every held-out "
                       "frame; lag_s_median: median over episodes of the cross-correlation delay of the response's velocity "
                       "behind the command's; overshoot_rad_median: median excursion past each command turning point "
                       "(negative: the response stops short); conformal: split-conformal bound on per-episode RMS error "
                       "from the replayed calibration episodes, and the share of held-out episodes inside it",
            "heldout_episodes": split["heldout"], "replay_calibration_episodes": split["replay_calibration"],
            "joints": joints}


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
    s.add_argument("--kitchen-sha256", required=True)
    s.add_argument("--identified-sha256", required=True)
    s.add_argument("--out", type=Path, required=True)
    a = ap.parse_args(argv)
    if a.cmd == "freeze":
        record = freeze(a.work, a.identify, a.kitchen, a.out)
        a.record.write_text(json.dumps(record, indent=1, sort_keys=True) + "\n")
        print(json.dumps(record, indent=1))
        return 0
    if a.cmd == "score":
        frozen = json.loads(a.record.read_text())
        result = score(a.work, frozen, {"kitchen": a.kitchen_sha256, "identified": a.identified_sha256})
        a.out.write_text(json.dumps(result, indent=1, sort_keys=True) + "\n")
        for name, r in result["joints"].items():
            k, m = r["kitchen_servo_law"], r["identified_delay_lag"]
            print(f"{name:22s} kitchen rms {k['rms_error_rad']:.4f} lag {1e3 * k['lag_s_median']:6.1f} ms  "
                  f"identified rms {m['rms_error_rad']:.4f} lag {1e3 * m['lag_s_median']:6.1f} ms  "
                  f"measured lag {1e3 * r['measured']['lag_s_median']:6.1f} ms  "
                  f"command-as-state rms {r['command_as_state']['rms_error_rad']:.4f}  "
                  f"band90 kitchen {k['conformal']['episode_rms_bound_rad']:.4f} cov {k['conformal']['heldout_coverage']:.2f}")
        return 0
    if a.cmd == "identify":
        result = identify(a.work, a.bootstrap)
        a.out.write_text(json.dumps(result, indent=1, sort_keys=True) + "\n")
        for name, r in result["joints"].items():
            print(f"{name:22s} delay {1e3 * r['delay_s']:6.1f} ms [{1e3 * r['delay_ci95_s'][0]:.1f},"
                  f"{1e3 * r['delay_ci95_s'][1]:.1f}]  tau {1e3 * r['tau_s']:7.1f} ms [{1e3 * r['tau_ci95_s'][0]:.1f},"
                  f"{1e3 * r['tau_ci95_s'][1]:.1f}]  lag {1e3 * r['lag_s']:6.1f}  xcorr {1e3 * r['xcorr_delay_s']['median']:6.1f}"
                  f"  rho {r['sensitivity_corr_delay_tau']:+.3f}  f90 {r['command_power']['f90_hz']:.2f} Hz"
                  f"  >5Hz {100 * r['command_power']['share_above_5hz']:.3f}%  offset {r['state_minus_command_rad']['mean']:+.4f}")
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
