"""Reported failures matter as much as the pass counts in C-03.S8."""
import io
from fractions import Fraction as Q
from pathlib import Path
import runpy
import unittest

audit = runpy.run_path(str(Path(__file__).resolve().parents[1] / "reference_inertias.py"))


def marker_rows(kind="fixed", inertia="0", child="", extra="", mass="0"):
    data = io.StringIO(f"""
    <robot name="r">
      <link name="base"><inertial>
        <mass value="2"/><inertia ixx="1" iyy="1" izz="1" ixy="0" ixz="0" iyz="0"/>
      </inertial></link>
      <link name="imu"><inertial>
        <mass value="{mass}"/><inertia ixx="{inertia}" iyy="0" izz="0" ixy="0" ixz="0" iyz="0"/>
        {extra}
      </inertial></link>
      <joint name="mount" type="{kind}"><parent link="base"/><child link="imu"/></joint>
      {child}
    </robot>""")
    data.stem = "synthetic"
    return list(audit["links"](data))


class InertialAudit(unittest.TestCase):
    def test_legal_marker_only(self):
        self.assertEqual(marker_rows()[1]["s2"], "not-applicable")
        for illegal in (marker_rows(kind="revolute"), marker_rows(inertia="0.001"),
                        marker_rows(child='<joint type="fixed"><parent link="imu"/>'
                                          '<child link="camera"/></joint>')):
            self.assertEqual(illegal[1]["body"], "imu")
            self.assertEqual(illegal[1]["s2"], "fail")
            self.assertEqual(illegal[1]["refusal"], "FROB-REF-104")

    def test_ambiguous_or_malformed_marker_is_not_exempt(self):
        for extra in ('<mass value="1"/>', '<inertia ixx="1"/>',
                      '<origin xyz="0 0 0"/><origin xyz="1 0 0"/>'):
            with self.subTest(extra=extra), self.assertRaisesRegex(ValueError, "synthetic/imu"):
                marker_rows(extra=extra)
        with self.assertRaisesRegex(ValueError, "synthetic/imu invalid mass"):
            marker_rows(mass="nan")
        with self.assertRaisesRegex(ValueError, "synthetic/ambiguous expected one parent"):
            marker_rows(child='<joint name="ambiguous" type="fixed"><parent link="base"/>'
                              '<parent link="imu"/><child link="camera"/></joint>')

    def test_full_rotational_tensor(self):
        result = audit["report"]("counterexample", "bad.xy", Q(1), [Q(0)]*3,
                                 list(map(Q, (1, 1, 1, "3/4", 0, 0))))
        self.assertEqual(result["offending_pivot"], 1)
        self.assertEqual(result["value"], "-5/8")
        self.assertEqual(result["s2"], "fail")

    def test_extent_is_not_inferred_from_inertia(self):
        body = ("synthetic", "body", Q(1), [Q("3/50"), Q(0), Q(0)],
                [Q("1/1000")]*3 + [Q(0)]*3)
        self.assertEqual(audit["report"](*body)["s3"], "not-evaluated")
        exact = audit["report"](*body, radius=Q("1/10"))
        self.assertEqual(exact["s3"], "pass")
        self.assertEqual(exact["needed_m2"], "51/10000")
        failed = audit["report"](*body, radius=Q("7/100"))
        self.assertEqual(failed["s3"], "fail")
        self.assertEqual(failed["refusal"], "FROB-REF-106")
        self.assertEqual(failed["available_m2"], "49/10000")

    def test_real_robots(self):
        paths = sorted(audit["URDF"].glob("*.urdf"))
        self.assertTrue(audit["ROBOT_FILES"].issubset({p.stem for p in paths}))
        for path in paths:
            rows = list(audit["links"](path))
            self.assertTrue(any(r["s2"] == "pass" for r in rows))
            for row in rows:
                self.assertNotIn("fail", (row["s2"], row["s3"]), row)

    def test_written_quantities_and_unit(self):
        rows = list(audit["validate_fixtures"]())
        self.assertEqual([r.get("refusal") for r in rows],
                         ["FROB-REF-106", None, "FROB-REF-168", None])
        with self.assertRaises(ValueError):
            audit["qty"]("0.4 mm", "m")


if __name__ == "__main__":
    unittest.main()
