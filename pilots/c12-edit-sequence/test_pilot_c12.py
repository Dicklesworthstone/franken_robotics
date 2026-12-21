#!/usr/bin/env python3
"""Unit tests for PILOT-C-12 (N10a-19).

Covers all six named unit tests from N10a-19 plus the three potency controls,
CX-036 additive-peak control, and full 64-edit sequence byte-equality verification:
  - functor_products_deterministic
  - influence_superset
  - mirror_swap_reuse
  - bus_edit_invalidates_global
  - two_finger_not_pruned
  - reversed_port_refused
"""

from __future__ import annotations

import copy
import sys
import unittest
from fractions import Fraction
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import pilot_c12 as p  # noqa: E402

REPO_ROOT = Path(__file__).resolve().parents[2]


class TestPilotC12(unittest.TestCase):
    def test_functor_products_deterministic(self) -> None:
        """Each prototype functor returns identical canonical bytes on repeated evaluation."""
        d1 = p.make_default_quadruped()
        d2 = p.make_default_quadruped()
        r1 = p.evaluate_full(d1)
        r2 = p.evaluate_full(d2)
        self.assertEqual(len(r1), len(p.ALL_PRODUCT_NAMES))
        for name in p.ALL_PRODUCT_NAMES:
            self.assertEqual(r1[name], r2[name], f"non-deterministic product {name}")

    def test_influence_superset(self) -> None:
        """Mutating any field outside a product's influence record leaves the product
        byte-identical; mutating a field inside may change it."""
        base = p.make_default_quadruped()
        # Check every product against an edit outside its recorded influence set.
        for name in p.ALL_PRODUCT_NAMES:
            base_bytes, infl = p.evaluate_product(base, name)
            # Top-level comment is never read by any functor.
            self.assertNotIn("meta.comment", infl)
            m_out = copy.deepcopy(base)
            m_out["meta"]["comment"] = "mutated-outside-influence"
            out_bytes, _ = p.evaluate_product(m_out, name)
            self.assertEqual(base_bytes, out_bytes, f"{name} changed on unread field")

        # For FL local kinematics, mutating RR thigh length is outside FL's influence set.
        fl_bytes, fl_infl = p.evaluate_product(base, "kin.leg.FL.local")
        self.assertNotIn("legs.RR.l_thigh", fl_infl)
        self.assertIn("legs.FL.l_thigh", fl_infl)
        m_rr = copy.deepcopy(base)
        m_rr["legs"]["RR"]["l_thigh"] = Fraction(9, 20)
        self.assertEqual(fl_bytes, p.evaluate_product(m_rr, "kin.leg.FL.local")[0])

        # Mutating FL thigh length IS inside FL's influence set and changes its bytes.
        m_fl = copy.deepcopy(base)
        m_fl["legs"]["FL"]["l_thigh"] = Fraction(9, 20)
        self.assertNotEqual(fl_bytes, p.evaluate_product(m_fl, "kin.leg.FL.local")[0])

    def test_mirror_swap_reuse(self) -> None:
        """After swapping FL and FR leaf modules, RL and RR products are served
        from the memo table and equal the recomputed ones byte for byte."""
        d = p.make_default_quadruped()
        d["legs"]["FL"]["l_thigh"] = Fraction(34, 100)
        eng = p.IncrementalMemoEngine()
        eng.compile(d)

        d["legs"]["FL"], d["legs"]["FR"] = d["legs"]["FR"], d["legs"]["FL"]
        inc, _recomp, reused = eng.compile(d)
        full = p.evaluate_full(d)

        for leg in ("RL", "RR"):
            for kind in ("kin", "geo", "dyn", "bud"):
                pname = f"{kind}.leg.{leg}.local"
                self.assertIn(pname, reused, f"expected hind sibling {pname} reused")
                self.assertEqual(inc[pname], full[pname])
        for pname in p.ALL_PRODUCT_NAMES:
            self.assertEqual(inc[pname], full[pname], f"stale {pname} after mirror swap")

    def test_bus_edit_invalidates_global(self) -> None:
        """Lowering the bus current limit recomputes every electrical and thermal product."""
        d = p.make_default_quadruped()
        eng = p.IncrementalMemoEngine()
        eng.compile(d)

        d["bus"]["i_max"] = Fraction(19, 1)
        inc, recomp, reused = eng.compile(d)
        full = p.evaluate_full(d)

        for pname in ("bud.electrical", "bud.thermal", "bud.global"):
            self.assertIn(pname, recomp, f"expected {pname} invalidated by bus edit")
            self.assertEqual(inc[pname], full[pname])
        # Leg-local products remain reused across a shared bus current-limit edit.
        for leg in p.LEGS:
            self.assertIn(f"kin.leg.{leg}.local", reused)

    def test_two_finger_not_pruned(self) -> None:
        """KA-080 / CX-036: budget product reports 0 one-tick schedules, 2 two-tick schedules,
        and retains the feasible task; additive-peak mutant falsely prunes it."""
        d = p.make_default_quadruped()
        be = p.eval_bud_electrical(p.TrackedView(d))
        tf = be["two_finger_bus"]
        self.assertEqual(tf["one_tick_schedules"], 0)
        self.assertEqual(tf["two_tick_schedules"], 2)
        self.assertTrue(tf["feasible"])

        tf_mut = p.eval_bud_electrical(p.TrackedView(d), additive_peak_bug=True)["two_finger_bus"]
        self.assertFalse(tf_mut["feasible"])

    def test_reversed_port_refused(self) -> None:
        """C-12.S6: reversed port sign is refused with FROB-REF-108."""
        d = p.make_default_quadruped()
        ok_res = p.check_wiring(p.TrackedView(d))
        self.assertTrue(ok_res["ok"])

        d["wires"][0]["to_dir"] = "out"
        bad_res = p.check_wiring(p.TrackedView(d))
        self.assertFalse(bad_res["ok"])
        self.assertTrue(
            any(r["code"] == "FROB-REF-108" for r in bad_res["refusals"]),
            f"expected FROB-REF-108, got {bad_res['refusals']}",
        )

    def test_potency_controls_and_64_edit_sequence(self) -> None:
        """All 64 edits produce 0 stale products, leaf_local < full, no_read == 0,
        and all 3 potency controls + CX-036 are caught."""
        rep = p.run_pilot(REPO_ROOT, plant=None)
        self.assertEqual(rep["edits_completed"], 64)
        self.assertEqual(rep["stale_count"], 0)
        self.assertTrue(rep["leaf_local_strictly_fewer"])
        self.assertTrue(rep["no_read_zero"])
        self.assertEqual(rep["verdict"], "falsifier-rejected")

        # Planted omit-bus-influence serves stale bud.thermal -> caught!
        p1 = p.run_pilot(REPO_ROOT, plant="omit-bus-influence")
        self.assertEqual(p1["verdict"], "falsifier-holds")
        self.assertGreater(p1["stale_count"], 0)

        # Planted hash-only-reuse -> refused with FROB-REF-835!
        p2 = p.run_pilot(REPO_ROOT, plant="hash-only-reuse")
        self.assertEqual(p2["verdict"], "falsifier-holds")
        self.assertIn("FROB-REF-835", p2["refusal_error"] or "")

        # Planted no-memo-aa -> every edit recomputes all 29/29 products!
        p3 = p.run_pilot(REPO_ROOT, plant="no-memo-aa")
        self.assertEqual(p3["stale_count"], 0)
        self.assertFalse(p3["leaf_local_strictly_fewer"])
        self.assertFalse(p3["no_read_zero"])
        self.assertEqual(p3["verdict"], "falsifier-holds")

        # Planted additive-peak-bus (CX-036) -> falsely prunes two-finger fixture!
        p4 = p.run_pilot(REPO_ROOT, plant="additive-peak-bus")
        self.assertEqual(p4["verdict"], "falsifier-holds")
        self.assertGreater(p4["stale_count"], 0)


if __name__ == "__main__":
    unittest.main()
