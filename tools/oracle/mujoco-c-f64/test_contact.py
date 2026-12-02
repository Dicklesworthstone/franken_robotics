"""Independent SI known answers for the published MuJoCo contact capture command."""
import hashlib
import json
import math
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest

import numpy as np


SCRIPT = Path(__file__).resolve().with_name("capture_contact.py")
PIN = "3.2.7"
DT = 0.001
G = 9.81
COLUMNS = [
    "time_s", "x_m", "y_m", "z_m", "vx_m_s", "vy_m_s", "vz_m_s",
    "contact_count", "penetration_m", "fx_N", "fy_N", "fz_N",
]


class ContactCaptures(unittest.TestCase):
    def command(self, case, out, pin=PIN, ok=True):
        result = subprocess.run(
            [sys.executable, str(SCRIPT), "--case", case, "--pin", pin, "--out", str(out)],
            capture_output=True, text=True, timeout=30,
        )
        self.assertEqual(result.returncode == 0, ok, result.stderr)
        return result

    def read_capture(self, path):
        raw_header, payload = path.read_bytes().split(b"\n", 1)
        header = json.loads(raw_header)
        self.assertEqual(header["pin"], PIN)
        self.assertEqual(header["layout"], COLUMNS)
        self.assertEqual(header["data_sha256"], hashlib.sha256(payload).hexdigest())
        self.assertEqual(header["count"], 1001)
        self.assertEqual(len(payload), 8 * header["count"] * len(COLUMNS))
        data = np.frombuffer(payload, dtype="<f8").reshape(-1, len(COLUMNS))
        self.assertTrue(np.isfinite(data).all())
        np.testing.assert_allclose(data[:, 0], np.arange(len(data)) * DT, rtol=0, atol=2e-13)
        counts = data[:, 7]
        np.testing.assert_array_equal(counts, np.floor(counts))
        self.assertTrue((counts >= 0).all())
        self.assertTrue((data[:, 8] >= 0).all())
        self.assertTrue((data[:, 11] >= -1e-12).all())
        return header, data

    def check_step_impulses(self, data, mass):
        # The contact force on the moving body is in world axes at the
        # beginning of the interval. Add gravity separately.
        force = data[:-1, 9:12] + np.array([0.0, 0.0, -mass * G])
        impulse = DT * force
        momentum_change = mass * np.diff(data[:, 4:7], axis=0)
        np.testing.assert_allclose(impulse, momentum_change, atol=1e-9, rtol=1e-8)

    def test_box_slide_diagonal_coulomb_deceleration_and_world_impulses(self):
        with tempfile.TemporaryDirectory() as directory:
            path = Path(directory) / "box.fixture"
            self.command("box-slide", path)
            header, data = self.read_capture(path)
        np.testing.assert_allclose(data[0, 4:6], [math.sqrt(2), math.sqrt(2)], atol=1e-10)
        # Soft contact can lift the body off the floor; its normal force need
        # not equal weight over a short window. Check the recorded acceleration
        # against both the measured velocity change and actual normal impulse.
        a, b = data[40], data[160]
        dv = np.linalg.norm(a[4:6]) - np.linalg.norm(b[4:6])
        deceleration = dv / (b[0] - a[0])
        self.assertAlmostEqual(header["summary"]["deceleration_m_s2"], deceleration, places=11)
        sliding = data[40:160]
        self.assertAlmostEqual(deceleration, 0.8 * sliding[:, 11].mean(), delta=0.005 * deceleration)
        loaded = sliding[sliding[:, 11] > 1e-9]
        self.assertGreater(len(loaded), 0)
        self.assertTrue((loaded[:, 7] > 0).all())
        self.assertTrue((loaded[:, 9:11] < 0).all())
        ratios = np.linalg.norm(loaded[:, 9:11], axis=1) / loaded[:, 11]
        np.testing.assert_allclose(ratios, 0.8, rtol=0.005)
        np.testing.assert_allclose(sliding[:, 4], sliding[:, 5], rtol=1e-6, atol=1e-7)
        np.testing.assert_allclose(data[-50:, 4:7], 0, atol=1e-5)
        distance = np.linalg.norm(data[-1, 1:3] - data[0, 1:3])
        expected = 2.0**2 / (2 * 0.8 * G)
        self.assertAlmostEqual(distance, expected, delta=0.01 * expected)
        self.check_step_impulses(data, 1.0)

    def test_sphere_drop_ballistic_flight_impact_and_static_support(self):
        with tempfile.TemporaryDirectory() as directory:
            path = Path(directory) / "sphere.fixture"
            self.command("sphere-rest", path)
            _, data = self.read_capture(path)
        self.assertAlmostEqual(data[0, 3], 0.15, places=12)
        np.testing.assert_array_equal(data[0, 4:7], 0)
        flight = data[:80]
        np.testing.assert_array_equal(flight[:, 7:12], 0)
        np.testing.assert_allclose(flight[:, 6], -G * flight[:, 0], atol=1e-11)
        np.testing.assert_allclose(flight[:, 3], 0.15 - 0.5 * G * flight[:, 0]**2,
                                   rtol=0, atol=0.0004)
        first_hit = data[np.flatnonzero(data[:, 7] > 0)[0], 0]
        self.assertAlmostEqual(first_hit, math.sqrt(2 * (0.15 - 0.10) / G), delta=2 * DT)
        # An impact impulse temporarily exceeds the 2 kg sphere's weight.
        self.assertGreater(data[:, 11].max(), 2 * 2 * G)
        np.testing.assert_allclose(data[:, [1, 2, 4, 5, 9, 10]], 0, atol=1e-10)
        settled = data[-50:]
        np.testing.assert_array_equal(settled[:, 7], 1)
        self.assertTrue((settled[:, 8] > 0).all())
        np.testing.assert_allclose(settled[:, 8], 0.10 - settled[:, 3], atol=1e-10)
        # For one normal row with constant impedance d, static equilibrium
        # balances (1-d) g against penetration / (timeconst * dampratio)^2.
        expected_depth = (1 - 0.9) * G * (0.02 * 1.0)**2
        np.testing.assert_allclose(settled[:, 8], expected_depth, rtol=1e-5)
        np.testing.assert_allclose(settled[:, 6], 0, atol=1e-5)
        np.testing.assert_allclose(settled[:, 11], 2 * G, rtol=1e-5)
        self.check_step_impulses(data, 2.0)

    def test_payload_is_reproducible_wrong_pin_and_existing_output_refuse(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            for case in ("box-slide", "sphere-rest"):
                with self.subTest(case=case):
                    first, second = root / (case + ".fixture"), root / (case + "-again.fixture")
                    self.command(case, first)
                    original = first.read_bytes()
                    self.command(case, second)
                    self.assertEqual(original.split(b"\n", 1)[1], second.read_bytes().split(b"\n", 1)[1])
                    self.command(case, first, ok=False)
                    self.assertEqual(first.read_bytes(), original)
            refused = root / "refused.fixture"
            self.command("sphere-rest", refused, pin="0.0", ok=False)
            self.assertFalse(refused.exists())


if __name__ == "__main__":
    unittest.main()
