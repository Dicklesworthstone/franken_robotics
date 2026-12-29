"""Guards for the genuine archived inputs used by N38a-11, run at the repo root."""
import io
import sys
import tempfile
import unittest
import zipfile
from pathlib import Path

from archive_pilots import (
    CASES, REVISIONS, archive_bytes, cadence_values, compare_cadence,
    recorded_counts, unpack, verify_archive, withdrawn_print,
)
from pilot_results import power


class ArchiveTests(unittest.TestCase):
    def test_byte_flip_is_refused_before_extraction(self):
        for revision in REVISIONS:
            data = bytearray(archive_bytes(revision))
            verify_archive(data, revision)
            data[len(data) // 2] ^= 1
            with self.assertRaisesRegex(ValueError, "unexpected archive"):
                unpack(data, revision, Path("target"))

    def test_withdrawn_order_even_if_labelled(self):
        stem = "wheel spectral radii 1.4820, 0.9207, "
        control = "undamped control 2.7075"
        self.assertTrue(withdrawn_print(stem + control))
        self.assertTrue(withdrawn_print(stem + control.split()[-1]))
        self.assertFalse(withdrawn_print(stem + "instantaneous 2.6917, " + control))
        self.assertFalse(withdrawn_print("instantaneous " + control))

    def test_archived_cells_and_aggregate_are_separate_checks(self):
        # This checks the archive reader, never a substitute for the model replay.
        for rev in REVISIONS:
            raw = archive_bytes(rev)
            verify_archive(raw, rev)
            sweep = []
            with zipfile.ZipFile(io.BytesIO(raw)) as archive:
                for case in CASES:
                    text = archive.read(f"sill/sensitivity/pilot_{case}.out").decode()
                    header, *lines = text.splitlines()
                    args = dict(field.split("=", 1) for field in header.split())
                    sample = {k: float(args[k]) for k in ("dt", "k", "cn", "rotor", "ctrl_hz")}
                    counts = recorded_counts(lines)
                    sample.update(tag=args["tag"], cells=[
                        dict(design=d, edge=e, payload_offset_m=p, counts=c)
                        for (d, e, p), c in counts.items()
                    ])
                    for design in ("A", "B"):
                        n = sum(c["success"] for (d, _, _), c in counts.items() if d == design)
                        sample[design] = dict(successes=n, total=150, fraction=f"{n/150:.3f}")
                    sweep.append(sample)
            report = dict(archive_revision=rev, sweep=sweep)
            self.assertEqual(compare_cadence(report), [])
            self.assertEqual([s["A"]["successes"] for s in sweep], [14, 150, 40, 89, 150, 150])
            self.assertEqual([s["B"]["successes"] for s in sweep], [117, 150, 142, 150, 150, 150])
            self.assertEqual(cadence_values(sweep)["success_1khz_or_inertia_low"], "0.267")
            # Keep every success rate unchanged. The changed failure type must be visible.
            bucket = sweep[0]["cells"][0]["counts"]
            bucket["stall"] -= 1
            bucket["timeout"] += 1
            differences = compare_cadence(report)
            self.assertEqual(len(differences), 1)
            self.assertEqual(differences[0]["cell"], ("A", "sharp", -0.04))
            sweep[0]["cells"][1] = sweep[0]["cells"][0]
            with self.assertRaisesRegex(ValueError, "duplicate cell"):
                compare_cadence(report)

    def test_power_refuses_incomplete_or_mixed_runs(self):
        with self.assertRaisesRegex(ValueError, "incomplete power table"):
            power("", 0)
        with self.assertRaisesRegex(ValueError, "wrong seed"):
            power("pt14 2 5 0.25 10 100000 0 0 0 0 0 0 0", 3)

    def test_archive_and_revision_work_outside_repo_root(self):
        import os
        import tempfile
        from pilot_results import revision

        orig_cwd = os.getcwd()
        with tempfile.TemporaryDirectory() as tmp:
            os.chdir(tmp)
            try:
                rev = revision()
                self.assertEqual(len(rev), 40)
                for archive_rev in REVISIONS:
                    verify_archive(archive_bytes(archive_rev), archive_rev)
            finally:
                os.chdir(orig_cwd)

    def test_serialization_error_leaves_no_partial_output_file(self):
        import archive_pilots
        from unittest import mock

        with tempfile.TemporaryDirectory() as tmp:
            out = Path(tmp) / "nan_report.json"
            target = Path(tmp) / "unpacked"
            with (
                mock.patch.object(archive_pilots, "archive_bytes", return_value=b""),
                mock.patch.object(archive_pilots, "unpack", return_value=target),
                mock.patch.dict(
                    archive_pilots.DRIVERS,
                    {"fixed": lambda _d: {"values": {"bad": float("nan")}}},
                ),
                mock.patch.object(
                    sys,
                    "argv",
                    [
                        "archive_pilots.py",
                        "fixed",
                        "--target",
                        str(target),
                        "--revision",
                        next(iter(REVISIONS)),
                        "--out",
                        str(out),
                    ],
                ),
            ):
                with self.assertRaises(ValueError):
                    archive_pilots.main()
            self.assertFalse(out.exists(), "partial output file must not be created on serialization error")

            import pilot_results
            in_pilot = Path(tmp) / "in_pilot.json"
            in_pilot.write_text("{}", encoding="utf-8")
            out_pilot = Path(tmp) / "nan_pilot.json"
            with (
                mock.patch.object(pilot_results, "archive_row", return_value={"values": {"bad": float("nan")}}),
                mock.patch.object(pilot_results, "result", return_value={"values": {"bad": float("nan")}}),
                mock.patch.object(
                    sys,
                    "argv",
                    [
                        "pilot_results.py",
                        "--row",
                        "13",
                        "--seed",
                        "0",
                        "--input",
                        str(in_pilot),
                        "--command",
                        "noop",
                        "--out",
                        str(out_pilot),
                    ],
                ),
            ):
                with self.assertRaises(ValueError):
                    pilot_results.main()
            self.assertFalse(out_pilot.exists(), "pilot_results must not leave partial file on NaN")


if __name__ == "__main__":
    unittest.main()
