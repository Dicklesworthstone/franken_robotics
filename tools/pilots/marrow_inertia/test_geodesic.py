"""N13-29 deterministic controls. Execute only after the registration commit."""
from fractions import Fraction as Q
from pathlib import Path
import runpy
import unittest

g = runpy.run_path(str(Path(__file__).with_name("geodesic.py")))


class TestGeodesic(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        g["registration"]()
        cls.data = g["experiment"]()

    def test_diagonal_geodesic_table(self):
        for direction, steps in [("forward", range(1, 11)),
                                 ("backward", (11, 12, 13, 14, 15, 16, 18, 20, 25, 30))]:
            rows = self.data[direction]
            self.assertEqual([Q(v["t"])*10 for v in rows], list(steps))
            for k, row in zip(steps, rows, strict=True):
                # Independently bracket the **tenth powers** in the rational field.
                s = 10-k if row["reverse"] else k
                moments = [Q(1, 300)**10, Q(1, 1200)**10*Q(16)**s,
                           Q(1, 1200)**10*Q(16)**s, Q(4)**s]
                for bounds, exact in zip(row["diagonal"], moments, strict=True):
                    lo, hi = [Q(int(x), 1 << 200) for x in bounds]
                    self.assertLessEqual(lo**10, exact)
                    self.assertGreaterEqual(hi**10, exact)
                    self.assertLess(hi-lo, Q(1, 1 << 150))

    def test_midpoint_is_cube(self):
        self.assertTrue(self.data["midpoint"])
        for pair, q in zip(self.data["forward"][4]["diagonal"], [Q(1, 300)]*3+[2], strict=True):
            self.assertLessEqual(int(pair[0]), q * (1 << 200))
            self.assertGreaterEqual(int(pair[1]), q * (1 << 200))

    def test_euclidean_extrapolation_indefinite_at_16_15(self):
        self.assertEqual(self.data["zero_times"], ["16/15", "4/3"])
        for row in self.data["backward"]:
            self.assertLess(Q(row["linear_minors"][1]), 0)
            self.assertEqual(Q(row["euclidean"][3]), 4-3*Q(row["t"]))

    def test_transport_identity_shifted_frame(self):
        for row in self.data["forward"]:
            proof = row["transport"]
            self.assertLess(int(proof["width"]), 1 << 50)
            self.assertTrue(proof["overlaps"])
            for (a, b), (c, d) in zip(proof["lhs"], proof["rhs"], strict=True):
                self.assertLessEqual(max(int(a), int(c)), min(int(b), int(d)))

    def test_wrong_geodesic_is_caught(self):
        lo, hi = map(int, self.data["wrong_midpoint_xx"])
        self.assertGreater(lo, Q(1, 120)*(1 << 200))
        self.assertGreaterEqual(hi, lo)
        self.assertTrue(self.data["entrywise_detected"])

    def test_sylvester_minors_positive(self):
        for point in self.data["forward"] + self.data["backward"]:
            self.assertTrue(all(int(m[0]) > 0 for m in point["minors"]))
            if not point["reverse"]:
                self.assertTrue(all(int(m[0]) > 0 for m in point["transport"]["minors"]))

    def test_interval_guards(self):
        exact = g["enclose"]
        with self.assertRaises(ArithmeticError):
            _ = exact(1) / exact(0)
        with self.assertRaises(ArithmeticError):
            exact(-1).sqrt()
        with self.assertRaises(ArithmeticError):
            g["power"]((exact(2), exact(0), exact(0), exact(2)), 5)
        self.assertTrue((exact(Q(-4, 7))*exact(Q(1, 3))).contains(Q(-4, 21)))


if __name__ == "__main__":
    unittest.main()
