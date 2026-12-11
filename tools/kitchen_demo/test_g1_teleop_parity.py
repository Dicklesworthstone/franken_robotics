import unittest

import numpy as np

from tools.kitchen_demo import g1_teleop_data as data
from tools.kitchen_demo import g1_teleop_parity as par

FPS = 30.0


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
    i = {"codebase_version": "v3.0", "fps": 30.0, "total_episodes": 2,
         "features": {"action": dict(feat), "observation.state": dict(feat), "timestamp": {}, "episode_index": {},
                      "frame_index": {}}}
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

    def test_the_declared_split_is_disjoint_and_by_contiguous_blocks(self):
        cal, held = set(data.CALIBRATION), set(data.HELDOUT)
        self.assertFalse(cal & held)
        self.assertEqual(len(held), 40)
        self.assertEqual(min(held), max(cal) + 1)
        self.assertTrue(set(data.REPLAY_CALIBRATION) <= cal)
        self.assertGreaterEqual(len(data.REPLAY_CALIBRATION), 19)


if __name__ == "__main__":
    unittest.main()
