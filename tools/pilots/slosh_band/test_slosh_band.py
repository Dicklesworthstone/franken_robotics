import os
import random
import shutil
import tempfile
import unittest
from decimal import Decimal as D
from pathlib import Path

from slosh_band import (
    ASSET,
    BAND,
    PROTOCOL,
    REGISTER,
    ROOT,
    canonical,
    compare_receipt,
    deep_limit,
    is_git_checkout_root,
    measure,
    mode,
    record,
    verify,
)


def _stage_non_git_archive(tag: str) -> tuple[Path, Path]:
    base = Path(os.environ.get("BIG_SCRATCH") or tempfile.gettempdir())
    dst = Path(tempfile.mkdtemp(prefix=f"frob_n19b12_{tag}_", dir=base))
    p = record((ROOT / REGISTER).read_bytes())
    (result,) = p["result"]
    receipt_rel = (
        "receipts/pilots/" + result["receipt"].removeprefix("blake3:") + ".json"
    )
    for rel in (REGISTER, PROTOCOL, ASSET, receipt_rel):
        target = dst / rel
        target.parent.mkdir(parents=True, exist_ok=True)
        shutil.copyfile(ROOT / rel, target)
    return dst, dst / receipt_rel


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
        if is_git_checkout_root(ROOT):
            self.assertEqual(replay["commit_order_source"], "git_ancestry")
            self.assertNotEqual(replay["frozen"], replay["scored"])
        else:
            self.assertEqual(replay["commit_order_source"], "ledger_seq_only_no_git")
            self.assertLess(
                int(replay["protocol_ledger_seq"]), int(replay["result_ledger_seq"])
            )
        self.assertEqual(replay["verdict"], result["verdict"])
        result["grid"][0]["in_band"] = not result["grid"][0]["in_band"]
        with self.assertRaisesRegex(ValueError, "First differing grid point 0"):
            verify(canonical(result))

    def test_verify_non_git_archive_tree(self):
        archive, _ = _stage_non_git_archive("clean")
        self.assertFalse(is_git_checkout_root(archive))
        replay = verify(canonical(measure()), root=archive)
        self.assertEqual(replay["commit_order_source"], "ledger_seq_only_no_git")
        self.assertEqual(replay["protocol_ledger_seq"], "0001")
        self.assertEqual(replay["result_ledger_seq"], "0002")
        self.assertEqual(replay["verdict"], "falsifier-rejected")

    def test_verify_rejects_non_increasing_ledger_seq_without_git(self):
        archive, _ = _stage_non_git_archive("bad_seq")
        reg_path = archive / REGISTER
        raw = reg_path.read_text(encoding="utf-8")
        start = raw.index('id = "PILOT-HAB-01"')
        res_pos = raw.index("[[pilot.result]]", start)
        seq_pos = raw.index('ledger_seq = "0002"', res_pos)
        mutated = (
            raw[:seq_pos]
            + 'ledger_seq = "0001"'
            + raw[seq_pos + len('ledger_seq = "0002"') :]
        )
        reg_path.write_text(mutated, encoding="utf-8")
        with self.assertRaisesRegex(ValueError, "ledger order"):
            verify(canonical(measure()), root=archive)

    def test_verify_rejects_tampered_receipt_in_non_git_archive(self):
        archive, receipt_path = _stage_non_git_archive("tampered_receipt")
        receipt_path.write_bytes(receipt_path.read_bytes() + b" ")
        with self.assertRaisesRegex(ValueError, "Receipt does not match"):
            verify(canonical(measure()), root=archive)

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
