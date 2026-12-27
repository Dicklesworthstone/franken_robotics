import hashlib
import json
import tempfile
import unittest
from pathlib import Path

from tools.kitchen_demo import energystar_combi as es

HERE = Path(__file__).resolve().parent
FROZEN = HERE / "combi_energystar_prediction.json"
FROZEN_SHA256 = "3c9a203998d6d54ab42f55915bcb90745da1dfa790d8888218544df1eff83471"


def row(pd_id, kw, pans=20, preheat="4.00", idle="1.70", **extra):
    r = {
        ":id": f"row-{pd_id}",
        "pd_id": str(pd_id),
        "brand_name": "Maker",
        "model_number": f"M{pd_id}",
        "product_type": "Combination",
        "oven_classification": "Type II - Floor and roll-in units",
        "heat_source_fuel_type": "Electric",
        "input_rate_kw": str(kw),
        "half_size_and_full_size_steam_pan_capacity": None if pans is None else str(pans),
        "convection_mode_pre_heat_time_min": preheat,
        "electric_oven_convection_mode_idle_energy_rate_kw": idle,
        "electric_oven_convection_mode_pre_heat_energy_kwh": "2",
        "steam_mode_pre_heat_time_min": "3.00",
        "electric_oven_steam_mode_idle_energy_rate_kw": "1.50",
    }
    r.update(extra)
    return r


class RowFilter(unittest.TestCase):
    def test_a_rating_typed_in_watts_is_read_in_kilowatts_and_flagged(self):
        n = es.normalize(row(1, 76400, pans=40))
        self.assertAlmostEqual(n["input_kw"], 76.4)
        self.assertIn("input_rate_in_watts", n["flags"])
        self.assertTrue(es.credible(n))
        clean = es.normalize(row(2, 37.2))
        self.assertEqual(clean["input_kw"], 37.2)
        self.assertEqual(clean["flags"], [])

    def test_an_input_too_small_for_its_pans_is_not_credible(self):
        n = es.normalize(row(3, 2.6, pans=20, preheat="6.43", idle=None))
        self.assertIn("input_rate_below_pan_load", n["flags"])
        self.assertFalse(es.credible(n))
        self.assertEqual(es.roll_in_class([row(3, 2.6)], 0, 100, 20), [])

    def test_a_sixty_minute_preheat_is_impossible_and_dropped(self):
        n = es.normalize(row(4, 31.6, preheat="60.00", steam_mode_pre_heat_time_min="60.00"))
        self.assertIsNone(n["values"]["convection_preheat_min"])
        self.assertIsNone(n["values"]["steam_preheat_min"])
        self.assertIn("convection_preheat_min_impossible", n["flags"])
        self.assertIn("steam_preheat_min_impossible", n["flags"])
        for bad in ("0", "-1", "nan", "inf", "x"):
            self.assertIsNone(es.normalize(row(5, 37, preheat=bad))["values"]["convection_preheat_min"], bad)
        self.assertEqual(es.normalize(row(6, 37, preheat="2.90"))["values"]["convection_preheat_min"], 2.9)

    def test_text_cells_parse_and_an_idle_above_the_rating_is_impossible(self):
        self.assertEqual(es.normalize(row(7, "37.7", idle=" 1.65 "))["values"]["convection_idle_kw"], 1.65)
        n = es.normalize(row(8, 37.7, idle="1650"))
        self.assertIsNone(n["values"]["convection_idle_kw"])
        self.assertIn("convection_idle_kw_impossible", n["flags"])

    def test_the_class_keeps_credible_type_ii_electric_combis_of_the_rating_and_pan_count(self):
        rows = [
            row(10, 37.0), row(11, 38.5), row(12, 38.6), row(13, 36.9), row(14, 37.2, pans=22),
            row(15, 37.2, heat_source_fuel_type="Gas"),
            row(16, 37.2, oven_classification="Type I - Table, countertop, and stand mounted units"),
            row(17, 37.2, product_type="Convection"), row(18, 37200),
        ]
        self.assertEqual([m["pd_id"] for m in es.roll_in_class(rows, 37.0, 38.5, 20)], [10, 11, 18])

    def test_nonpositive_input_rate_or_pan_capacity_is_flagged_and_not_credible(self):
        for bad_kw in (0, -5):
            n = es.normalize(row(19, bad_kw, pans=None))
            self.assertIsNone(n["input_kw"])
            self.assertIn("input_rate_impossible", n["flags"])
            self.assertFalse(es.credible(n))
        bad_pans = es.normalize(row(20, 37.2, pans=0))
        self.assertIsNone(bad_pans["pans"])
        self.assertIn("pan_capacity_impossible", bad_pans["flags"])
        # 37.2 kW * 0.5 h + 0.5 kWh rounding = 19.1 kWh max credible preheat energy; 25 kWh is impossible.
        bad_kwh = es.normalize(row(20, 37.2, electric_oven_convection_mode_pre_heat_energy_kwh="25"))
        self.assertIsNone(bad_kwh["values"]["convection_preheat_kwh"])
        self.assertIn("convection_preheat_kwh_impossible", bad_kwh["flags"])
        with self.assertRaises(ValueError):
            es.rows_known_at_freeze("2026-12-11T00:00:00Z", "2026-12-10T23:59:59")
        with self.assertRaises(ValueError):
            es.rows_known_at_freeze("2026-12-11T00:00:00", "2026-12-10T23:59:59Z")
        with self.assertRaises(ValueError):
            es.compare(
                {
                    "energyStarPdId": 19, "pans": 20, "frozenAt": "2026-12-11T00:00:00Z",
                    "run": {"ratedW": 37200.0}, "twin": {"wasmSha256": "0" * 64},
                    "prediction": {"convection": {"preheatS": 90.0, "idleKw": 1.8, "preheatKwh": 0.8},
                                   "steam": {"preheatS": 120.0, "idleKw": 1.5}},
                },
                [row(19, 0, pans=20)],
                37.0,
                38.5,
            )


class Comparison(unittest.TestCase):
    def prediction(self, rated_w=37200.0, pans=20):
        return {
            "energyStarPdId": 20, "pans": pans, "frozenAt": "2026-12-11T00:00:00Z",
            "run": {"ratedW": rated_w}, "twin": {"wasmSha256": "0" * 64},
            "prediction": {"convection": {"preheatS": 90.0, "idleKw": 1.8, "preheatKwh": 0.8},
                           "steam": {"preheatS": 120.0, "idleKw": 1.5}},
        }

    def test_gap_ratio_and_class_position_come_from_the_chosen_row_and_its_class(self):
        rows = [row(20, 37.2, preheat="4.00", idle="2.00"), row(21, 38.2, preheat="3.00", idle="1.50"),
                row(22, 37.0, preheat="60.00", idle="1.90")]
        out = es.compare(self.prediction(), rows, 37.0, 38.5)
        q = out["quantities"]
        self.assertEqual(out["row"]["row_id"], "row-20")
        self.assertEqual(out["class_members"], [20, 21, 22])
        self.assertAlmostEqual(q["convection_preheat_min"]["gap"], 1.5 - 4.0)
        self.assertAlmostEqual(q["convection_preheat_min"]["ratio"], 1.5 / 4.0)
        self.assertEqual(q["convection_preheat_min"]["class"]["models"], 2)
        self.assertEqual(q["convection_preheat_min"]["class_position"], "below")
        self.assertEqual(q["convection_idle_kw"]["class_position"], "within")
        self.assertEqual(q["convection_idle_kw"]["class"], {"min": 1.5, "max": 2.0, "models": 3, "distinct_values": 3})

    def test_the_twin_must_have_run_at_the_rows_rating_and_pans(self):
        rows = [row(20, 37.2)]
        with self.assertRaises(ValueError):
            es.compare(self.prediction(rated_w=38200.0), rows, 37.0, 38.5)
        with self.assertRaises(ValueError):
            es.compare(self.prediction(pans=22), rows, 37.0, 38.5)
        with self.assertRaises(ValueError):
            es.compare(self.prediction(), [row(21, 37.2)], 37.0, 38.5)

    def test_a_prediction_frozen_after_the_rows_were_read_says_so(self):
        with tempfile.TemporaryDirectory() as d:
            files = {name: Path(d) / f"{name}.json" for name in ("rows", "prediction", "out")}
            files["rows"].write_text(json.dumps([row(20, 37.2)]))
            files["prediction"].write_text(json.dumps(self.prediction()))
            sha = hashlib.sha256(files["prediction"].read_bytes()).hexdigest()
            for fetched_at, known in (("2026-12-11T00:00:01Z", False), ("2026-12-10T23:59:59Z", True)):
                self.assertEqual(es.main(["--rows", str(files["rows"]), "--prediction", str(files["prediction"]),
                                          "--prediction-sha256", sha, "--frozen-commit", "x",
                                          "--fetched-at", fetched_at, "--out", str(files["out"])]), 0)
                record = json.loads(files["out"].read_text())
                self.assertEqual(record["prediction"].get("rows_known_at_freeze", False), known)
                self.assertEqual(any("had been read before" in note for note in record["notes"]), known)

    def test_the_comparison_refuses_a_prediction_other_than_the_frozen_one(self):
        self.assertEqual(hashlib.sha256(FROZEN.read_bytes()).hexdigest(), FROZEN_SHA256)
        with tempfile.TemporaryDirectory() as d:
            changed = Path(d) / "prediction.json"
            text = FROZEN.read_text().replace('"idleKw":1.9775', '"idleKw":1.6775')
            self.assertNotEqual(text, FROZEN.read_text())
            changed.write_text(text)
            rows = Path(d) / "rows.json"
            rows.write_text(json.dumps([]))
            with self.assertRaises(SystemExit):
                es.main(["--rows", str(rows), "--prediction", str(changed), "--prediction-sha256", FROZEN_SHA256,
                         "--frozen-commit", "f18fdc58", "--fetched-at", "now", "--out", str(Path(d) / "out.json")])


if __name__ == "__main__":
    unittest.main()
