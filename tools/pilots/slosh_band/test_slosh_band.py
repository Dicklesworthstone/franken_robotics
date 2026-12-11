import random
import unittest
from decimal import Decimal as D

from slosh_band import (
    BAND,
    canonical,
    compare_receipt,
    deep_limit,
    measure,
    mode,
    verify,
)


class SloshBand(unittest.TestCase):
    def test_worked_point(self):
        omega, hz = mode(D(".30"), D(".10"))
        self.assertEqual((round(omega, 4), round(hz, 4)), (D("8.9556"), D("1.4253")))
        shallow, _ = mode(D(".30"), D(".05"))
        self.assertLess(shallow, omega)
        self.assertEqual(round(shallow, 2), D("7.03"))

    def test_table(self):
        for length, depth, expected in [
            (150, 100, "2.247"),
            (600, 30, "0.450"),
            (530, 50, "0.651"),
            (200, 60, "1.695"),
            (400, 240, "1.365"),
        ]:
            hz = mode(D(length) / 1000, D(depth) / 1000)[1]
            self.assertAlmostEqual(hz, D(expected), delta=D(expected) / 1000)

    def test_deep_limits(self):
        self.assertAlmostEqual(deep_limit(D(".1249")), D("2.5"), delta=D(".001"))
        self.assertAlmostEqual(deep_limit(D(".7807")), D(1), delta=D(".001"))
        self.assertLess(deep_limit(D(".8")), BAND[0])

    def test_short_shallow_in_band(self):
        low, edge, high = (mode(D(".1"), D(h) / 1000)[1] for h in (10, 35, 50))
        self.assertTrue(BAND[0] < low < BAND[1] < high)
        self.assertEqual(round(low, 3), D("1.541"))
        self.assertAlmostEqual(edge, D("2.5"), delta=D(".0125"))
        self.assertEqual(round(high, 3), D("2.676"))

    def test_monotone_in_fill(self):
        rng = random.Random(446)
        for _ in range(10_000):
            length = D(rng.randrange(50, 1201)) / 1000
            depth = D(rng.randrange(10, 301)) / 1000
            self.assertLess(mode(length, depth / 2)[1], mode(length, depth)[1])

    def test_higher_modes(self):
        for n, expected in [(2, "17.52"), (3, "22.66")]:
            self.assertEqual(round(mode(D(".30"), D(".10"), n)[0], 2), D(expected))

    def test_plants(self):
        for box in ("short-deep", "long"):
            result = measure(box)
            self.assertEqual(result["verdict"], "falsifier-holds")
            self.assertEqual(result["in_band_intervals"], [])
        self.assertEqual(measure("worked")["verdict"], "falsifier-rejected")

    def test_first_difference(self):
        result = measure()
        frozen = canonical(result)
        self.assertEqual(compare_receipt(frozen, frozen), result)
        result["grid"][7]["hz"][1] = "0"
        with self.assertRaisesRegex(ValueError, "First differing grid point 7"):
            compare_receipt(frozen, canonical(result))
        with self.assertRaisesRegex(ValueError, "Malformed slosh receipt"):
            compare_receipt(frozen, b"{")
        with self.assertRaisesRegex(ValueError, "Receipt bytes differ"):
            compare_receipt(frozen, frozen.rstrip())

    def test_registered_replay(self):
        result = measure()
        replay = verify(canonical(result))
        self.assertNotEqual(replay["frozen"], replay["scored"])
        self.assertEqual(replay["verdict"], result["verdict"])
        result["grid"][0]["in_band"] = not result["grid"][0]["in_band"]
        with self.assertRaisesRegex(ValueError, "First differing grid point 0"):
            verify(canonical(result))

    def test_grid_and_intervals(self):
        result = measure()
        self.assertEqual(canonical(result), canonical(measure()))
        self.assertEqual(
            [(r["length_mm"], r["fill_pct"]) for r in result["grid"]],
            [(length, fill) for length in (229, 289) for fill in range(30, 81)],
        )
        selected = {
            (s["length_mm"], fill)
            for s in result["in_band_intervals"]
            for fill in range(s["fill_pct"][0], s["fill_pct"][1] + 1)
        }
        self.assertEqual(len(selected), result["count_in_band"])
        for row in result["grid"]:
            f1, f2, f3 = map(D, row["hz"])
            self.assertTrue(f1 < f2 < f3)
            self.assertEqual(row["in_band"], BAND[0] <= f1 <= BAND[1])
            self.assertEqual(
                row["in_band"], (row["length_mm"], row["fill_pct"]) in selected
            )
