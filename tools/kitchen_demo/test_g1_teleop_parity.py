"""Run with python3 -m tools.kitchen_demo.test_g1_teleop_parity [--recorded].

The explicit --recorded exercise requires the archived real files. G1_REPLAY_DIR may point
to a relocated copy containing the manifest, both predictors and the three source artifacts.
"""

import copy
import io
import math
import os
import subprocess
import sys
import tempfile
import time
import unittest
import zipfile
from pathlib import Path

import numpy as np

from tools.kitchen_demo import g1_teleop_data as data
from tools.kitchen_demo import g1_teleop_parity as par

FPS = 30.0
FRAME_S = 1 / FPS
NATIVE_HEADER = "# simulated G1 arm joint positions (rad) at 30 fps: kitchen servo law, base welded\n"


def smooth_signal(n, cutoff_hz, seed):
    """Band-limited noise: white noise with its spectrum cut above `cutoff_hz`."""
    rng = np.random.default_rng(seed)
    spec = np.fft.rfft(rng.standard_normal(n))
    spec[np.fft.rfftfreq(n, 1 / FPS) > cutoff_hz] = 0
    x = np.fft.irfft(spec, n)
    return x / x.std()


def delayed_lagged(u, delay_s, tau_s):
    """Exact periodic response of a pure delay times a first-order lag (applied in the frequency domain)."""
    f = np.fft.rfftfreq(len(u), 1 / FPS)
    w = 2j * np.pi * f
    return np.fft.irfft(np.fft.rfft(u) * np.exp(-w * delay_s) / (1 + w * tau_s), len(u))


class DelayEstimation(unittest.TestCase):
    def test_factored_grid_matches_direct_complex_residuals(self):
        u = smooth_signal(84, 5, 42)
        eps = [(u, delayed_lagged(u, 0.067, 0.03)), (u, u * 0.8)]
        table = par.sse_table(eps)
        for actual, (x, y) in zip(table, eps, strict=True):
            f, X, Y = par.spectra(x, y)
            expected = (abs(Y - par.response(f, par.DELAYS, par.TAUS) * X) ** 2).sum(axis=2)
            np.testing.assert_allclose(actual, expected, rtol=1e-10, atol=1e-10)

    def test_cross_correlation_recovers_a_sub_frame_delay(self):
        for true_frames in (0.0, 1.0, 2.4, 3.7):
            u = smooth_signal(3000, 3.0, 7)
            y = delayed_lagged(u, true_frames / FPS, 0.0)
            est = par.xcorr_delay(u, y)
            self.assertLess(abs(est - true_frames), 0.25, (true_frames, est))

    def test_the_grid_fit_separates_delay_and_lag_when_the_command_is_broadband(self):
        eps = []
        for seed in range(4):
            u = smooth_signal(2048, 12.0, seed)
            eps.append((u, delayed_lagged(u, 0.040, 0.050)))
        d, tau = par.fit(par.sse_table(eps))
        self.assertLess(abs(d - 0.040), 0.0035, d)
        self.assertLess(abs(np.log(tau / 0.050)), 0.07, tau)
        self.assertLess(par.sensitivity_correlation(eps, d, tau), 0.9)

    def test_slow_commands_confound_delay_and_lag(self):
        eps = [(u, delayed_lagged(u, 0.040, 0.050)) for u in (smooth_signal(2048, 0.4, s) for s in range(4))]
        self.assertGreater(par.sensitivity_correlation(eps, 0.040, 0.050), 0.99)
        # The sum is still recovered: the low-frequency phase is set by delay + lag.
        d, tau = par.fit(par.sse_table(eps))
        self.assertLess(abs(d + tau - 0.090), 0.01, (d, tau))

    def test_command_power_quantiles(self):
        u = smooth_signal(4096, 2.0, 3)
        q = par.power_quantiles([(u, u)])
        self.assertLessEqual(q["f99_hz"], 2.0 + 1e-9)
        self.assertLess(q["share_above_5hz"], 1e-6)
        self.assertLess(q["f50_hz"], q["f90_hz"])


class LagVerdict(unittest.TestCase):
    @staticmethod
    def historical():
        path = Path(par.__file__).with_name("g1_teleop_frozen.json")
        return data.parse_json(par.checked_bytes(path, par.V1_SHA256))["identify"]

    def test_recorded_width_and_endpoint_distance_disagree(self):
        ident = self.historical()
        result = par.lag_verdict(ident)
        self.assertEqual(result["status"], "unresolved")
        self.assertIsNone(result["decision_rule"])
        self.assertEqual(result["widest_joint"], "kLeftWristYaw")
        self.assertAlmostEqual(result["joints"]["kLeftWristYaw"]["width_frames"], 1.0413212573754713)
        self.assertLess(max(j["max_distance_frames"] for j in result["joints"].values()), 1)
        self.assertTrue(all(j["valid_draws"] is None for j in result["joints"].values()))
        ident["joints"] = dict(reversed(list(ident["joints"].items())))
        self.assertEqual(result, par.lag_verdict(ident))

    def test_one_frame_boundary_and_one_wide_joint(self):
        # Test-only functional: require every full width <= one frame. No production rule is selected.
        ident = self.historical()
        for row in ident["joints"].values():
            row.update(delay_s=0.0, tau_s=0.01, lag_s=0.01, lag_ci95_s=[0.009, 0.011])
        name = data.ARM_JOINTS[-1]
        frame = FRAME_S
        for end, relation in (
            (math.nextafter(frame, 0), "below"),
            (frame, "equal"),
            (math.nextafter(frame, 1), "above"),
        ):
            ident["joints"][name]["lag_ci95_s"] = [0, end]
            result = par.lag_verdict(ident)
            self.assertEqual(all(j["width_s"] <= frame for j in result["joints"].values()), relation != "above")
            self.assertEqual(result["joints"][name]["width_vs_frame"], relation)
            self.assertEqual(result["joints"][name]["width_s"], end)
            self.assertEqual(result["status"], "unresolved")
        ident["joints"][name]["lag_ci95_s"] = [0, 0.2]
        v = par.lag_verdict(ident)
        self.assertEqual(v["widest_joint"], name)
        self.assertEqual(v["joints"][name]["width_frames"], 6)
        self.assertEqual(v["joints"][name]["max_distance_frames"], 0.19 * FPS)
        self.assertIn(par.lag_summary(v), par.identifiability_note(ident))

    def test_bad_clock_fit_bounds_and_draws_cannot_earn_a_verdict(self):
        original = self.historical()
        for fps in (0, -1, 60, math.nan, math.inf):
            with self.assertRaises(par.LagError):
                par.lag_verdict(original, fps)
        for budget in (0, 1, 1.5, True):
            with self.assertRaises(par.LagError):
                par.lag_verdict(dict(original, bootstrap=budget))
        name = data.ARM_JOINTS[2]
        for change in (
            None,
            {"lag_ci95_s": [math.nan, 1]},
            {"lag_ci95_s": [0, math.inf]},
            {"lag_ci95_s": [0, 10**310]},
            {"lag_s": 10**310},
            {"lag_ci95_s": [0.1, 0.01]},
            {"lag_ci95_s": [70, 110]},
            {"tau_s": -1},
            {"lag_s": 42},
            {"command_power": {"f90_hz": 0}},
            {"valid_draws": 199, "failed_draws": []},
            {"valid_draws": 198, "failed_draws": [0, 0]},
        ):
            fit = copy.deepcopy(original)
            if change is None:
                del fit["joints"][name]
            else:
                fit["joints"][name].update(change)
            with self.subTest(change=change), self.assertRaises(par.LagError) as error:
                par.lag_verdict(fit)
            self.assertEqual(error.exception.joint, name)

    def test_anticorrelated_draws_keep_paired_sums_and_count_ties(self):
        # Draw fits alternate between (100 ms, 1 ms) and (0 ms, 100 ms).
        table = np.ones((2, len(par.DELAYS), len(par.TAUS)))
        table[0, 30, 0] = table[1, 0, 80] = 0
        weights = np.array([[2, 0], [0, 2], [1, 1]])
        result = par.bootstrap_intervals(table, weights, "wrist")
        self.assertEqual(result["failed_draws"], [2])
        self.assertEqual(result["valid_draws"], 2)
        self.assertLess(np.ptp(result["lag_ci95_s"]), FRAME_S)
        self.assertGreater(np.ptp(result["delay_ci95_s"]) + np.ptp(result["tau_ci95_s"]), FRAME_S)
        with self.assertRaisesRegex(par.LagError, "failed draws"):
            par.bootstrap_intervals(np.ones_like(table), weights, "wrist")


class Metrics(unittest.TestCase):
    def test_the_identified_model_lags_a_step_by_its_time_constant_after_its_delay(self):
        u = np.r_[np.zeros(30), np.ones(300)]
        y = par.lag_model(u, 0.1, 0.2, 0.0)
        k63 = int(np.argmax(y >= 1 - np.exp(-1)))
        self.assertAlmostEqual(k63 / FPS, 1.0 + 0.1 + 0.2, delta=1.5 / FPS)
        self.assertEqual(par.lag_model(u, 0.0, 0.0, 0.25)[40], 1.25)

    def test_overshoot_is_positive_only_for_a_response_that_passes_the_turning_point(self):
        t = np.arange(600) / FPS
        u = np.sin(2 * np.pi * 0.3 * t)
        self.assertTrue(len(par.overshoot(u, u)) >= 6)
        self.assertTrue(all(abs(x) < 1e-12 for x in par.overshoot(u, u)))
        self.assertTrue(all(x > 0.09 for x in par.overshoot(u, 1.1 * u)))
        self.assertTrue(all(x < 0 for x in par.overshoot(u, 0.8 * u)))


def info(**over):
    names = list(data.ARM_JOINTS) + [f"hand{i}" for i in range(14)]
    feat = {"dtype": "float32", "shape": [28], "names": [names]}
    i = {
        "codebase_version": "v3.0",
        "fps": 30.0,
        "total_episodes": 2,
        "features": {
            "action": dict(feat),
            "observation.state": dict(feat),
            "timestamp": {},
            "episode_index": {},
            "frame_index": {},
        },
    }
    i.update(over)
    return i


class LoaderFields(unittest.TestCase):
    def test_a_dataset_with_the_expected_fields_passes(self):
        data.check_fields(info())

    def test_wrong_fields_are_refused(self):
        bad_order = info()
        bad_order["features"]["action"] = dict(bad_order["features"]["action"])
        names = list(bad_order["features"]["action"]["names"][0])
        names[0], names[1] = names[1], names[0]
        bad_order["features"]["action"]["names"] = [names]
        missing = info()
        del missing["features"]["timestamp"]
        shape = info()
        shape["features"]["observation.state"] = {**shape["features"]["observation.state"], "shape": [26]}
        for bad in (info(fps=50.0), info(codebase_version="v2.0"), bad_order, missing, shape):
            with self.assertRaises(ValueError):
                data.check_fields(bad)

    def test_episode_columns_are_checked(self):
        n = 5
        t, frame = np.arange(n) / FPS, np.arange(n)
        a = np.zeros((n, 14))
        data.check_episode(0, t, frame, a, a)
        with self.assertRaises(ValueError):
            data.check_episode(0, t * 1.1, frame, a, a)
        with self.assertRaises(ValueError):
            data.check_episode(0, t, frame[::-1], a, a)
        nan = a.copy()
        nan[2, 3] = np.nan
        with self.assertRaises(ValueError):
            data.check_episode(0, t, frame, a, nan)
        with self.assertRaises(ValueError):
            data.check_episode(0, t, frame, a[:, :13], a)
        for value in (np.nan, np.inf):
            bad = t.copy()
            bad[1] = value
            with self.assertRaisesRegex(ValueError, "timestamps"):
                data.check_episode(0, bad, frame, a, a)

    def test_the_declared_split_is_disjoint_and_by_contiguous_blocks(self):
        cal, held = set(data.CALIBRATION), set(data.HELDOUT)
        self.assertFalse(cal & held)
        self.assertEqual(len(held), 40)
        self.assertEqual(min(held), max(cal) + 1)
        self.assertTrue(set(data.REPLAY_CALIBRATION) <= cal)
        self.assertGreaterEqual(len(data.REPLAY_CALIBRATION), 19)


def scratch():
    return Path(tempfile.mkdtemp(prefix="frob-g1-", dir=os.environ.get("BIG_SCRATCH") or None))


def cli(stage, work, *args, error=None):
    start = time.monotonic()
    result = subprocess.run(
        [sys.executable, "-I", "-B", par.__file__, stage, "--work", work, *args],
        capture_output=True,
        text=True,
        timeout=100,
        check=False,
    )
    print(
        f"{work.name} {stage}: exit={result.returncode} elapsed={time.monotonic() - start:.3f}s",
        result.stdout,
        result.stderr,
        flush=True,
    )
    if error is None:
        result.check_returncode()
    elif result.returncode == 0 or error not in result.stderr:
        raise AssertionError(f"expected refusal containing {error}")
    return result.stdout if error is None else result.stderr


def score_args(record, pins, out):
    return (
        "--record",
        record,
        "--record-sha256",
        pins["record_sha256"],
        "--identified-sha256",
        pins["identified_sha256"],
        "--kitchen-sha256",
        pins["kitchen_sha256"],
        "--out",
        out,
    )


class InputIntegrity(unittest.TestCase):
    def test_series_requires_one_matching_clock_and_producer(self):
        commands = "# G1 arm commands (rad) at 30 fps; joints: " + " ".join(data.URDF_JOINTS) + "\n"
        body = "episode 1 2\n" + (" ".join(["1"] * 14) + "\n") * 2

        def read(header, is_command):
            return par.read_series(Path("series.txt"), raw=(header + body).encode(), commands=is_command)

        for expected, other in ((commands, NATIVE_HEADER), (NATIVE_HEADER, commands)):
            self.assertEqual(read(expected, expected == commands)[1].shape, (2, 14))
            for bad in (
                "",
                other,
                expected.replace("30 fps", "60 fps"),
                expected.replace("(rad)", "(deg)"),
                expected + expected,
                expected + other.replace("30 fps", "60 fps"),
            ):
                with self.subTest(expected=expected, bad=bad), self.assertRaisesRegex(ValueError, "header"):
                    read(bad, expected == commands)

        with self.assertRaisesRegex(ValueError, "command header"):
            read(commands.replace(data.URDF_JOINTS[0], data.URDF_JOINTS[1]), True)

    def test_series_membership_and_shape_before_conversion(self):
        row = " ".join(["1"] * 14)
        header = "episode 1 2"
        valid = f"{header}\n{row}\n{row}\n"
        path = Path("series.txt")
        self.assertEqual(par.read_series(path, raw=(NATIVE_HEADER + valid).encode())[1].shape, (2, 14))
        for bad in (
            "",
            row,
            valid * 2,
            valid + row,
            f"{header}\n{row}",
            valid.replace(header, "episode 1"),
            valid.replace(row, row + " 1"),
            valid.replace(row, "nan " + row[2:]),
        ):
            with self.subTest(bad=bad), self.assertRaises(ValueError):
                par.read_series(path, raw=(NATIVE_HEADER + bad).encode())

    def test_duplicate_members_and_nonfinite_model_refused(self):
        with self.assertRaisesRegex(ValueError, "duplicate JSON"):
            data.parse_json(b'{"frames":{"1":2,"1":3}}')
        raw = io.BytesIO()
        with zipfile.ZipFile(raw, "w") as z:
            z.writestr("model_1.npy", b"x")
            with self.assertWarns(UserWarning):
                z.writestr("model_1.npy", b"x")
        with self.assertRaisesRegex(ValueError, "duplicate NPZ"):
            par.archive(raw.getvalue(), {}, [1], ("model",))
        for a in (np.full((2, 14), np.inf), np.zeros((2, 15))):
            raw = io.BytesIO()
            np.savez(raw, model_1=a)
            with self.assertRaisesRegex(ValueError, "model_1"):
                par.archive(raw.getvalue(), {"frames": {"1": 2}}, [1], ("model",))

    def test_episode_quantile_and_frame_rms_have_distinct_denominators(self):
        band, test = list(range(42)), [42, 43]
        split = {
            "arm_joints": ["j"],
            "dataset": "unit",
            "license": "unit",
            "heldout": test,
            "replay_calibration": band,
            "frames": {"42": 20, "43": 40},
            "sha256": {"heldout_states.npz": "unit"},
        }
        commands = {e: np.zeros((40 if e == 43 else 20, 1)) for e in band + test}
        cal = {f"state_{e}": commands[e] + e + 1 for e in band}
        held = {"state_42": commands[42] + 39, "state_43": commands[43] + 42}
        model = {f"model_{e}": v for e, v in commands.items()}
        result = par.metrics(
            split, commands, commands, model, held, cal, [], {"identified": "unit", "kitchen": "unit"}, "unit"
        )
        row = result["joints"]["j"]["kitchen_servo_law"]
        self.assertAlmostEqual(row["rms_error_rad"], np.sqrt((39**2 + 2 * 42**2) / 3))
        self.assertEqual(row["conformal"]["episode_rms_bound_rad"], 39)
        self.assertEqual(row["conformal"]["covered_episodes"], 1)
        self.assertEqual(row["conformal"]["heldout_coverage"], 0.5)


def miniature(band_shift=0.0, test_shift=0.0, flat_joint=None):
    """Keep the real role counts and axes. Use short generated signals, never recorded proof."""
    w = scratch()
    band, test = list(data.REPLAY_CALIBRATION), list(data.HELDOUT)
    frames, episodes, cal, held = {}, {}, {}, {}
    rng = np.random.default_rng(71)
    for e in (*data.CALIBRATION, *test):
        n = 20 + e % 3
        frames[str(e)] = n
        signal = rng.normal(size=(n, 14))
        if flat_joint is not None and e in data.FIT:
            signal[:, flat_joint] = 1.0
        episodes[e] = {"action": signal}
        state = np.roll(signal, 1, axis=0) * 0.8
        if e in test:
            held[f"state_{e}"] = state + test_shift
        else:
            cal[f"action_{e}"] = signal
            cal[f"state_{e}"] = state + (band_shift if e in band else 0)
            cal[f"t_{e}"] = np.arange(n) / data.FPS
    np.savez(w / "calibration.npz", **cal)
    np.savez(w / "heldout_states.npz", **held)
    data.write_commands(w / "replay_commands.txt", episodes, band + test)
    hashes = {n: data.sha256(w / n) for n in ("calibration.npz", "heldout_states.npz", "replay_commands.txt")}
    split = {
        "dataset": data.DATASET,
        "license": "Apache-2.0",
        "rule": data.RULE,
        "fps": data.FPS,
        "arm_joints": data.ARM_JOINTS,
        "urdf_joints": data.URDF_JOINTS,
        "frames": frames,
        "calibration": list(data.CALIBRATION),
        "replay_calibration": band,
        "heldout": test,
        "sha256": hashes,
    }
    (w / "split.json").write_bytes(par.encode(split))
    return w


def exercise(w):
    identification = cli("identify", w, "--bootstrap", "5", "--out", w / "fit.json")
    # A synthetic predictor that follows commands exactly, in the native predictor format.
    kitchen = w / "kitchen_predictions.txt"
    kitchen.write_bytes(NATIVE_HEADER.encode() + (w / "replay_commands.txt").read_bytes().split(b"\n", 1)[1])
    pins = data.parse_json(
        cli(
            "freeze",
            w,
            "--identify",
            w / "fit.json",
            "--kitchen",
            kitchen,
            "--out",
            w / "identified.npz",
            "--record",
            w / "freeze.json",
        )
    )
    scoring = cli("score", w, *score_args(w / "freeze.json", pins, w / "score.json"))
    fit, frozen, result = (
        data.parse_json((w / name).read_bytes()) for name in ("fit.json", "freeze.json", "score.json")
    )
    check = unittest.TestCase()
    verdict = result["lag_verdict"]
    check.assertEqual(verdict, fit["lag_verdict"])
    check.assertEqual(verdict, frozen["lag_verdict"])
    check.assertEqual(verdict["status"], "unresolved")
    check.assertTrue(all(j["valid_draws"] == 5 for j in verdict["joints"].values()))
    check.assertLess(max(j["width_s"] for j in verdict["joints"].values()), FRAME_S)
    check.assertEqual(pins["lag_summary"], par.lag_summary(verdict))
    for text in (identification, scoring, frozen["identifiability_note"]):
        check.assertIn(pins["lag_summary"], text)
    return pins, result


class RoleIsolation(unittest.TestCase):
    def test_bad_calibration_reports_the_joint_or_shared_clock_before_fitting(self):
        source = miniature()
        split = data.read_split(source)
        cal = par.calibration(source, split)
        e = data.FIT[0]
        for field, index, value, joint, reason in (
            ("state", (2, 3), np.nan, data.ARM_JOINTS[3], "state_"),
            ("action", (1, 9), np.inf, data.ARM_JOINTS[9], "action_"),
            ("t", 2, cal[f"t_{e}"][1], None, "timestamps"),
        ):
            with self.subTest(field=field):
                w = scratch()
                key = f"{field}_{e}"
                bad = cal[key].copy()
                bad[index] = value
                np.savez(w / "calibration.npz", **{**cal, key: bad})
                split["sha256"]["calibration.npz"] = data.sha256(w / "calibration.npz")
                (w / "split.json").write_bytes(par.encode(split))
                with self.assertRaisesRegex(par.LagError, reason) as err:
                    par.identify(w, boot=2)
                self.assertEqual(err.exception.joint, joint)
                out = w / "fit.json"
                error = data.parse_json(cli("identify", w, "--bootstrap", "2", "--out", out, error=reason))
                self.assertEqual((error["stage"], error["joint"], error["status"]), ("identify", joint, "invalid"))
                self.assertFalse(out.exists())

    def test_flat_joint_stops_identification_before_normalization(self):
        w = miniature(flat_joint=3)
        out = w / "fit.json"
        with np.errstate(all="raise"), self.assertRaisesRegex(par.LagError, "command power"):
            par.power_quantiles([(np.ones(30), np.zeros(30))])
        with np.errstate(all="raise"), self.assertRaisesRegex(par.LagError, "sensitivity"):
            par.sensitivity_correlation([(np.ones(30), np.zeros(30))], 0.01, 0.1)
        failure = subprocess.run(
            [sys.executable, "-I", "-B", par.__file__, "identify", "--work", w, "--out", out, "--bootstrap", "5"],
            capture_output=True,
            text=True,
            timeout=100,
            check=False,
        )
        print("flat command", failure.returncode, failure.stdout, failure.stderr)
        self.assertNotEqual(failure.returncode, 0)
        self.assertFalse(out.exists())
        error = data.parse_json(failure.stderr)
        self.assertEqual((error["stage"], error["joint"], error["status"]), ("identify", data.ARM_JOINTS[3], "invalid"))
        self.assertIn("command power", error["reason"])

    def test_freeze_and_score_recheck_the_calibration_verdict(self):
        w = miniature()
        pins, _ = exercise(w)
        record = data.parse_json((w / "freeze.json").read_bytes())
        changed = w / "changed-fit.json"
        forged_fit = copy.deepcopy(record["identify"])
        forged_fit["lag_verdict"]["status"] = "resolved"
        missing = copy.deepcopy(record["identify"])
        joint = missing["joints"][data.ARM_JOINTS[0]]
        del joint["valid_draws"], joint["failed_draws"]
        huge = copy.deepcopy(record["identify"])
        huge["joints"][data.ARM_JOINTS[3]]["lag_ci95_s"] = [0, 10**310]
        for fit, diagnostic in (
            (forged_fit, "lag verdict disagrees"),
            (missing, "require bootstrap draw counts"),
            (huge, "invalid lag_ci95_s bounds"),
        ):
            changed.write_bytes(par.encode(fit))
            error = cli(
                "freeze",
                w,
                "--identify",
                changed,
                "--kitchen",
                w / "kitchen_predictions.txt",
                "--record",
                w / "invalid-freeze.json",
                "--out",
                w / "invalid.npz",
                error=diagnostic,
            )
            refusal = data.parse_json(error)
            self.assertEqual((refusal["stage"], refusal["status"]), ("freeze", "invalid"))
            if fit is huge:
                self.assertEqual(refusal["joint"], data.ARM_JOINTS[3])
            self.assertFalse((w / "invalid-freeze.json").exists() or (w / "invalid.npz").exists())
        record["lag_verdict"]["status"] = "resolved"
        forged = w / "changed.json"
        forged.write_bytes(par.encode(record))
        pins["record_sha256"] = data.sha256(forged)
        out = w / "invalid-score.json"
        cli("score", w, *score_args(forged, pins, out), error="lag verdict disagrees")
        self.assertFalse(out.exists())

    def test_score_checks_v2_lag_evidence_before_opening_heldout_states(self):
        w = miniature()
        pins, _ = exercise(w)
        original = data.parse_json((w / "freeze.json").read_bytes())
        sealed = scratch()
        for name in ("split.json", "replay_commands.txt", "calibration.npz"):
            (sealed / name).symlink_to((w / name).resolve())
        # No heldout_states.npz here. A premature read fails with a different error.
        joint = data.ARM_JOINTS[0]
        missing_counts = copy.deepcopy(original)
        fit = missing_counts["identify"]
        del fit["joints"][joint]["valid_draws"], fit["joints"][joint]["failed_draws"]
        # Matching summaries must not turn a new fit into a historical one.
        for source in (fit, missing_counts):
            source["lag_verdict"]["joints"][joint].update(valid_draws=None, failed_draws=None)
        missing_summary = copy.deepcopy(original)
        del missing_summary["lag_verdict"]
        missing_fit_summary = copy.deepcopy(original)
        del missing_fit_summary["identify"]["lag_verdict"]
        for case, record, reason, affected in (
            ("counts", missing_counts, "require bootstrap draw counts", joint),
            ("frozen-summary", missing_summary, "lag verdict", None),
            ("fit-summary", missing_fit_summary, "lag verdict", None),
            ("calibration", dict(original, identify=None), "missing calibration", None),
        ):
            with self.subTest(case=case):
                path, out = sealed / f"{case}.json", sealed / f"{case}-score.json"
                path.write_bytes(par.encode(record))
                fresh = dict(pins, record_sha256=data.sha256(path))
                error = data.parse_json(cli("score", sealed, *score_args(path, fresh, out), error=reason))
                self.assertEqual((error["stage"], error["status"], error["joint"]), ("score", "invalid", affected))
                self.assertFalse(out.exists())

    def test_fit_freeze_and_score_on_independently_changed_roles(self):
        original = miniature()
        base, result = exercise(original)
        self.assertEqual((result["status"], result["reality"]), ("Scored", "no-claim"))
        self.assertEqual(result["cohort"]["fit_ids"], data.FIT)
        self.assertEqual(len(data.FIT), 336)
        for key in ("fit_band_overlap", "fit_test_overlap", "band_test_overlap"):
            self.assertEqual(result["cohort"][key], 0)
        for role, work in (("band", miniature(band_shift=5)), ("test", miniature(test_shift=5))):
            pins, shifted = exercise(work)
            self.assertEqual((original / "fit.json").read_bytes(), (work / "fit.json").read_bytes())
            self.assertEqual(base["identified_sha256"], pins["identified_sha256"])
            for joint, rows in result["joints"].items():
                before = rows["identified_delay_lag"]
                after = shifted["joints"][joint]["identified_delay_lag"]
                self.assertEqual(
                    before["conformal"]["episode_rms_bound_rad"] == after["conformal"]["episode_rms_bound_rad"],
                    role == "test",
                )
                self.assertEqual(before["rms_error_rad"] == after["rms_error_rad"], role == "band")


def recorded_clocks(source, kitchen, check):
    """Re-pin a wrong declaration so neither the CLI freeze nor score can rely on a stale digest to refuse it."""
    good = scratch()
    fit, record, model = good / "fit.json", good / "freeze.json", good / "model.npz"
    cli("identify", source, "--bootstrap", "5", "--out", fit)

    def freeze(work, native, out, manifest, error=None):
        return cli(
            "freeze", work, "--identify", fit, "--kitchen", native, "--out", out, "--record", manifest, error=error
        )

    pins = data.parse_json(freeze(source, kitchen, model, record))
    cli("score", source, *score_args(record, pins, good / "score.json"))
    result = data.parse_json((good / "score.json").read_bytes())
    check.assertEqual((result["cohort"]["heldout_frames"], len(result["joints"])), (31203, 14))
    check.assertEqual(result["lag_verdict"], data.parse_json(fit.read_bytes())["lag_verdict"])
    check.assertEqual(result["lag_verdict"]["status"], "unresolved")
    for commands in (False, True):
        w = scratch()
        bad = data.parse_json(record.read_bytes())
        command_file = source / "replay_commands.txt"
        original = command_file if commands else kitchen
        changed = w / original.name
        header, body = original.read_bytes().split(b"\n", 1)
        check.assertEqual(header.count(b"30 fps"), 1)
        changed.write_bytes(header.replace(b"30 fps", b"60 fps") + b"\n" + body)
        for name in bad["split"]["sha256"]:
            if name != changed.name:
                (w / name).symlink_to((source / name).resolve())
        if commands:
            bad["split"]["sha256"][changed.name] = data.sha256(changed)
        else:
            bad["kitchen_predictions"] = str(changed.resolve())
            bad["kitchen_sha256"] = data.sha256(changed)
        (w / "split.json").write_bytes(par.encode(bad["split"]))
        error = "wrong command header" if commands else "wrong native prediction header"
        print("attempt", changed.name, "60 fps with fresh pins", flush=True)
        freeze(w, bad["kitchen_predictions"], w / "model.npz", w / "freeze.json", error)
        check.assertFalse((w / "model.npz").exists() or (w / "freeze.json").exists())
        # A previously accepted v2 record must also be refused, before opening the held-out states.
        invalid = w / "invalid.json"
        invalid.write_bytes(par.encode(bad))
        repinned = dict(pins, record_sha256=data.sha256(invalid), kitchen_sha256=bad["kitchen_sha256"])
        cli("score", w, *score_args(invalid, repinned, w / "score.json"), error=error)
        check.assertFalse((w / "score.json").exists())


def recorded_replay():
    """Real archive E2E. Deliberately fail on missing artifacts instead of silently skipping."""
    here = Path(__file__).resolve().parent
    record = here / "g1_teleop_frozen.json"
    baseline = here / "g1_teleop_parity_results.json"
    f = data.parse_json(record.read_bytes())
    source = Path(os.environ.get("G1_REPLAY_DIR", Path(f["identified_predictions"]).parent))
    pins = {f"{k}_sha256": f[f"{k}_sha256"] for k in ("kitchen", "identified")}
    pins["record_sha256"] = par.V1_SHA256
    paths = {name: source / name for name in f["split"]["sha256"]}
    for model in ("kitchen", "identified"):
        p = Path(f[f"{model}_predictions"])
        paths[p.name] = source / p.name if "G1_REPLAY_DIR" in os.environ else p
    inputs = [record, baseline, source / "split.json", *paths.values()]
    before = [data.sha256(p) for p in inputs]
    split = data.read_split(source)
    revision = subprocess.check_output(["git", "rev-parse", "HEAD"], cwd=here, text=True, timeout=10).strip()
    print(revision, "pins", pins, "input SHA-256", before, flush=True)
    check = unittest.TestCase()

    def attempt(name, error=None, amend=None, corrupt=None, replace_pins=False):
        w = scratch()
        manifest = copy.deepcopy(split)
        if amend is not None:
            amend(manifest)
        for filename, src in paths.items():
            dest = w / filename
            if filename == corrupt:
                dest.write_bytes(src.read_bytes() + b"\n")
                if replace_pins:
                    manifest["sha256"][filename] = data.sha256(dest)
            else:
                dest.symlink_to(src.resolve())
        (w / "split.json").write_bytes(par.encode(manifest))
        test_pins = pins.copy()
        test_record = record
        if name == "swapped caller":
            test_pins["identified_sha256"] = pins["kitchen_sha256"]
        if name == "replaced freeze":
            forged = copy.deepcopy(f)
            forged["split"]["sha256"] = manifest["sha256"]
            for key in ("kitchen_sha256", "identified_sha256"):
                forged[key] = test_pins[key] = "0" * 64
            test_record = w / "replaced.json"
            test_record.write_bytes(par.encode(forged))
        out = w / "score.json"
        print("attempt", name, flush=True)
        cli("score", w, *score_args(test_record, test_pins, out), "--prediction-dir", w, error=error)
        if error is not None:
            check.assertFalse(out.exists())
            return
        result = data.parse_json(out.read_bytes())
        check.assertEqual(result["heldout_episodes"], list(data.HELDOUT))
        check.assertEqual(result["replay_calibration_episodes"], list(data.REPLAY_CALIBRATION))
        check.assertEqual(result["cohort"]["heldout_frames"], 31203)
        check.assertEqual(result["cohort"]["fit_band_overlap"], 42)
        check.assertEqual(result["lag_verdict"], par.lag_verdict(f["identify"]))
        check.assertEqual(result["lag_verdict"]["status"], "unresolved")
        check.assertEqual(result["reality"], "no-claim")
        expected = data.parse_json(baseline.read_bytes())["joints"]
        check.assertEqual(set(result["joints"]), set(data.ARM_JOINTS))
        for joint, rows in expected.items():
            for predictor, metrics in rows.items():
                actual = result["joints"][joint][predictor]
                if predictor != "measured":
                    band = actual["conformal"]
                    check.assertEqual(band.pop("rank"), 39)
                    check.assertEqual(band.pop("heldout_episodes"), 40)
                    check.assertEqual(band.pop("covered_episodes") / 40, band["heldout_coverage"])
                check.assertEqual(actual, metrics, (joint, predictor))
        print(f"exact numerical replay of {len(expected)} joints, 3 predictors, 31,203 held-out frames")

    try:
        attempt("original")
        attempt("omit 417", "split.heldout", lambda s: s["heldout"].pop())
        attempt("duplicate", "split.heldout", lambda s: s["heldout"].__setitem__(1, 378))
        attempt("swap", "split.heldout", lambda s: s["heldout"].reverse())
        attempt("overlap", "split.replay_calibration", lambda s: s["replay_calibration"].append(378))
        attempt("axis", "split.arm_joints", lambda s: s["arm_joints"].reverse())
        attempt("URDF", "split.urdf_joints", lambda s: s["urdf_joints"].reverse())
        attempt("fps", "split.fps", lambda s: s.update(fps=60))
        attempt("frames", "episode 417", lambda s: s["frames"].update({"417": 767}))
        for filename in paths:
            attempt(filename, "SHA-256", corrupt=filename)
        attempt("live rehash", "split.sha256", corrupt="replay_commands.txt", replace_pins=True)
        attempt("swapped caller", "prediction pin")
        attempt("replaced freeze", "record SHA-256", corrupt="replay_commands.txt", replace_pins=True)
        recorded_clocks(source, paths[Path(f["kitchen_predictions"]).name], check)
    finally:
        check.assertEqual(before, [data.sha256(p) for p in inputs])
    print("recorded replay and controls passed, source hashes unchanged")


if __name__ == "__main__":
    if sys.argv[1:] == ["--recorded"]:
        recorded_replay()
    else:
        unittest.main()
