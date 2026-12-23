"""Build-free checks of PILOT-SINEW-04 on invented data, never receipt inputs."""

import csv
import importlib.util
import io
import sys
import tempfile
import unittest
import xml.etree.ElementTree as ET
import zipfile
from decimal import Decimal as D
from pathlib import Path

SPEC = importlib.util.spec_from_file_location("sinew_ageing", Path(__file__).with_name("sinew_ageing.py"))
age = importlib.util.module_from_spec(SPEC)
sys.modules[SPEC.name] = age
SPEC.loader.exec_module(age)

TEST_K = age.Coefficients(D("0.01"), D("0.001"))
HEADER = ",".join(age.RAW) + "\n"
ROWS = [
    f"1,{age.START + 86400},1,1,2.964",
    f"2,{age.START + 4 * 86400},5,5,2.91",
    f"3,{age.START + 9 * 86400},9,9,2.856",
]
INPUT = HEADER + "\n".join(ROWS) + "\n"


def synthetic(k=TEST_K):
    # Set the two exponentials to one. Formula cells and cached values must
    # describe the same model even when testing on invented measurements.
    values = {"f": k.calendar, "c": k.cycling}
    return age.INPUTS[:5] + tuple(
        (name, values.get(name, D(0)), note) for name, _, note in age.INPUTS[5:]
    )


class AgeingTest(unittest.TestCase):
    def test_only_room_temperature_discharge_checkups(self):
        raw = "cyc_condition;cyc_charged;" + HEADER.replace(",", ";")
        for r in ROWS:
            for tag in ("1;0", "2;1", "2;0"):
                raw += tag + ";" + r.replace(",", ";") + "\n"
        self.assertEqual(age.extract_rows(io.StringIO(raw)), INPUT)
        for malformed in (
            raw.replace("cyc_condition", "unknown"),
            raw.replace("cyc_charged", "cyc_condition"),
            raw.replace("1;0;", "1;X;"),
            raw.replace("1;0;", "1;"),
            raw.replace("2;0;", "3;0;"),
        ):
            with self.subTest(data=malformed), self.assertRaises(ValueError):
                age.extract_rows(io.StringIO(malformed))

    def test_reject_corrupt_and_degenerate_inputs(self):
        for bad in (
            "", HEADER, HEADER + ROWS[0], INPUT.replace("2.91", "NaN"),
            INPUT.replace("2.91", "Infinity"), INPUT.replace("2.856", "3.0"),
            INPUT.replace("2.91", "2.9_1"), INPUT.replace("2.91", "1e3000000"),
            INPUT.replace("2.91", ""), INPUT.replace("2.91", "2.910;quit"),
            INPUT.replace(",5,5,", ",5,0,"), INPUT.replace(",5,5,", ",0,5,"),
            INPUT.replace(ROWS[1], ROWS[0]), INPUT.replace(ROWS[1], ROWS[1].split(",")[0]),
            INPUT.replace(ROWS[1].split(",")[1], ROWS[0].split(",")[1]),
        ):
            with self.subTest(source=bad), self.assertRaises((ValueError, ArithmeticError)):
                age.samples(bad)

    def test_exact_domain_boundary_and_both_throughput_directions(self):
        raw = INPUT.replace("2.91", "2.4").replace(",9,9,", ",8,10,")
        points = age.curve(age.samples(raw), TEST_K)
        self.assertEqual([p.raw[0] for p in points], [1, 3])
        self.assertEqual(points[-1].days, 9)
        self.assertEqual(points[-1].throughput, 18)
        self.assertEqual(points[-1].measured, D(".048"))
        self.assertEqual(points[-1].predicted, D(".048"))

    def test_largest_interior_error_and_inclusive_ten_percent(self):
        # Final fade .048 gives a fixed limit .0048, even for the middle point.
        for capacity, expected in (("2.8956", "falsifier-rejected"), ("2.8955", "falsifier-holds")):
            points = age.curve(age.samples(INPUT.replace("2.91", capacity)), TEST_K)
            r = age.summary(points)
            self.assertEqual(r["worst"], 2)
            self.assertEqual(D(r["threshold"]), D(".0048"))
            self.assertEqual(r["verdict"], expected)
            self.assertEqual(r["first_over"], 2 if expected == "falsifier-holds" else None)

    def test_dominant_term_and_error_direction(self):
        for k, term, factor in (
            (TEST_K, "calendar", "1.3"),
            (age.Coefficients(D(".004"), D(".001")), "cycling", "0.7"),
            (age.Coefficients(D(".006"), D(".001")), "calendar", "0.7"),
            (age.Coefficients(D(".002"), D(".003")), "cycling", "1.3"),
        ):
            last = age.curve(age.samples(INPUT), k)[-1]
            name, changed = age.perturb(k, last)
            self.assertEqual(name, term)
            for key in ("cycling", "calendar"):
                self.assertEqual(getattr(changed, key), getattr(k, key) * (D(factor) if key == term else 1))
            report, _ = age.evaluate(INPUT, synthetic(k))
            control = report["control"]
            self.assertEqual(control["verdict"], "falsifier-holds")
            self.assertGreaterEqual(D(control["endpoint_error"]), D(".15") * last.measured)
            self.assertGreaterEqual(D(control["endpoint_shift"]), D(".15") * last.predicted)

    def test_sheet_has_recalculable_formulas_and_exported_cache(self):
        report, files = age.evaluate(INPUT, synthetic())
        self.assertEqual(report["verdict"], "falsifier-rejected")
        self.assertEqual(files, age.evaluate(INPUT, synthetic())[1])
        with zipfile.ZipFile(io.BytesIO(files["sinew-ageing.ods"])) as z:
            self.assertEqual(z.namelist()[0], "mimetype")
            self.assertEqual(z.read("mimetype").decode(), age.MIME)
            content = z.read("content.xml")
            self.assertIn(b'xmlns:of="urn:oasis:names:tc:opendocument:xmlns:of:1.2"', content)
            inputs, curve = ET.fromstring(content).iter(age.TABLE + "table")
            formulas = [[c.get(age.TABLE + "formula") for c in r] for r in inputs]
            self.assertTrue(any("MAX([$Curve.L2:.L4])" in f for row in formulas for f in row if f))
            rows = curve.findall(age.TABLE + "table-row")[1:]
            self.assertEqual(len(rows), 3)
            for i, row in enumerate(rows, start=2):
                self.assertEqual(row[8].get(age.TABLE + "formula"), f"of:=[$Inputs.$B$15]*SQRT([.F{i}])")
                self.assertEqual(row[11].get(age.TABLE + "formula"), f"of:=ABS([.K{i}]-[.H{i}])")
        exported = list(csv.DictReader(io.StringIO(files["sinew-ageing.csv"].decode())))
        self.assertEqual(exported, report["points"])
        self.assertEqual([D(r["error"]) for r in exported], [0, 0, 0])

    def test_registration_must_precede_computation_and_pin_both_files(self):
        directory = Path(tempfile.mkdtemp(prefix="sinew-registration-test-"))
        protocol = directory / age.PROTOCOL
        protocol.parent.mkdir(parents=True)
        protocol.write_text("synthetic test protocol")
        reg = directory / age.REGISTRY
        reg.parent.mkdir(parents=True)
        body = f"""
[[pilot]]
id = "{age.PILOT}"
bead = "N15b-15"
tier = "F"
work_package = "WP-33"
gated_beads = ["N15b-17"]
falsifier = "largest error above 10% of the published end-of-curve fade"
fallback = {{ kill_gate = "KILL-SINEW-AGE" }}
status = "registered"
protocol = {{ path = "{age.PROTOCOL}", frozen = "2000-01-01", ledger_seq = "0001", blake3 = "{age.digest(protocol)}" }}
tool = {{ name = "tools/pilots/sinew_ageing.py", pin = "{age.digest(Path(age.__file__))}" }}
"""
        reg.write_text(body)
        self.assertEqual(age.registration(directory)["id"], age.PILOT)
        for corrupted in (
            body + body, body.replace("0001", "0002"), body.replace("10%", "20%"),
            body.replace("N15b-17", "N15b-16"), body.replace('pin = "', 'pin = "bad'),
            body.replace("2000-01-01", ""), body.replace("registered", "void"),
        ):
            reg.write_text(corrupted)
            with self.assertRaises(ValueError):
                age.registration(directory)
        reg.write_text(body)
        protocol.write_text("different protocol")
        with self.assertRaises(ValueError):
            age.registration(directory)

    def test_damaged_input_or_receipt_cannot_replay(self):
        report, files = age.evaluate(INPUT, synthetic())
        directory = Path(tempfile.mkdtemp(prefix="sinew-ageing-test-"))
        with self.assertRaisesRegex(ValueError, "manifest"):
            bad = directory / "not-the-archive"
            bad.write_bytes(b"wrong")
            age.extract(bad)
        for name, size, reason in (("P043.member", 115253, "member range"),
                                   (age.CELL, 8, "cell size"),
                                   (age.CELL, 543304, "cell data")):
            with self.subTest(name=name, size=size), self.assertRaisesRegex(ValueError, reason):
                bad = directory / name
                bad.write_bytes(b"0" * size)
                age.extract(bad)
        digests = age.files_at(directory, files, create=True)
        self.assertEqual(age.files_at(directory, files, create=False), digests)
        with self.assertRaises(FileExistsError):
            age.files_at(directory, files, create=True)
        with self.assertRaisesRegex(ValueError, "differ"):
            age.files_at(directory, {**files, "sinew-ageing.csv": b"edited"}, create=False)
        proof = directory / "receipts/pilots"
        proof.mkdir(parents=True)
        data = age.receipt_bytes(report)
        raw = directory / "synthetic"
        raw.write_bytes(data)
        key = age.digest(raw)
        (proof / (key.split(":")[1] + ".json")).write_bytes(data)
        protocol = {"blake3": "example", "ledger_seq": "0001", "frozen": "2000-01-01"}
        result = {"protocol_blake3": "example", "ledger_seq": "0002", "date": "2000-01-02",
                  "site": "host", "synthetic": False, "values": age.registered_values(report),
                  "verdict": report["verdict"], "receipt": key}
        reg = {"protocol": protocol, "status": report["verdict"], "result": [result]}
        age.check_record(directory, reg, report)
        with self.assertRaisesRegex(ValueError, "receipt differs"):
            age.check_record(directory, reg, {**report, "worst": 7})
        with self.assertRaisesRegex(ValueError, "observations differ"):
            age.check_record(directory, reg, {**report, "statistic": "0.5"})
        for edit in ({"date": "1999-01-01"}, {"ledger_seq": "0001"}, {"protocol_blake3": "other"},
                     {"ledger_seq": "invalid"}, {"site": "development-oracle"}, {"synthetic": True},
                     {"values": result["values"][1:]}, {"values": result["values"][::-1]},
                     {"verdict": "falsifier-holds"}, {"receipt": "../file"}):
            with self.assertRaises(ValueError):
                age.check_record(directory, {**reg, "result": [{**result, **edit}]}, report)


if __name__ == "__main__":
    unittest.main()
