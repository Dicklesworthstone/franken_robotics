"""Regression inputs for the libtest reader, independent of the live oracle."""

import sys
import unittest
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
from ids_oracle_metrics import observations


OUTPUT = """running 3 tests
test franken_kernel_text_forms_agree ... ok
test malformed_rejected_by_both ... ok
test noncanonical_hex_is_rejected_locally_and_audited_upstream ... ok

successes:

---- malformed_rejected_by_both stdout ----
frob.ids_oracle/1 malformed 256 260 0

---- franken_kernel_text_forms_agree stdout ----
frob.ids_oracle/1 roundtrips 10000 10000 10000

---- noncanonical_hex_is_rejected_locally_and_audited_upstream stdout ----
frob.ids_oracle/1 noncanonical 8 0 -

test result: ok. 3 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.1s
"""


class OracleMetricsTests(unittest.TestCase):
    def test_short_counts_reach_thresholds_unchanged(self):
        short = OUTPUT.replace("10000 10000 10000", "9999 0 7654")
        self.assertEqual(observations(short), (9999, 0, 7654, 256, 260, 8, 0, "-"))

    def test_disagreements_include_noncanonical_text_and_first_witness(self):
        different = OUTPUT.replace("256 260 0", "256 260 1").replace(
            "8 0 -", "8 2 TraceId=+abcd"
        )
        self.assertEqual(observations(different)[-2:], (3, "TraceId=+abcd"))

    def test_refuse_empty_filtered_failed_and_repeated_runs(self):
        for output in (
            "",
            "running 0 tests\ntest result: ok. 0 passed; 0 failed; 0 ignored; "
            "0 measured; 0 filtered out; finished in 0.0s\n",
            OUTPUT.replace("0 filtered out", "1 filtered out"),
            OUTPUT.replace("0 failed", "1 failed"),
            OUTPUT.replace("0 ignored", "1 ignored"),
            OUTPUT.replace("3 passed", "0 passed"),
            OUTPUT + OUTPUT,
        ):
            with self.subTest(output=output), self.assertRaises(ValueError):
                observations(output)

    def test_refuse_missing_duplicate_misplaced_and_invalid_records(self):
        marker = "frob.ids_oracle/1 malformed 256 260 0"
        for replacement in (
            "",
            marker + "\n" + marker,
            "---- franken_kernel_text_forms_agree stdout ----\n" + marker,
            marker.replace("256", "2e9"),
            marker.replace("260", "-1"),
            marker + " extra",
            marker.replace("/1", "/2"),
        ):
            with self.subTest(replacement=replacement), self.assertRaises(ValueError):
                observations(OUTPUT.replace(marker, replacement))

    def test_refuse_inconsistent_counts_or_witness(self):
        for record in ("8 1 -", "8 9 DecisionId=a", "8 0 TraceId=abcd", "8 1 garbage"):
            with self.subTest(record=record), self.assertRaises(ValueError):
                observations(OUTPUT.replace("8 0 -", record))


if __name__ == "__main__":
    unittest.main()
