"""Synthetic arithmetic controls only. The e2e comparison consumes real runs."""
import importlib.util
import itertools
from pathlib import Path
import unittest

FILE = Path(__file__).resolve().parents[1] / "cortex_equivariance.py"
SPEC = importlib.util.spec_from_file_location("cortex", FILE)
study = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(study)


class Methods(unittest.TestCase):
    def test_paired_ratio_upper_bound_computation(self):
        for numerator in (6,8):
            pairs = [(numerator * i + i % 3 - 1, 10*i) for i in range(3,13)]
            result = study.exact_step_ratio(pairs)
            self.assertEqual(result["outcomes"], 10**10)
            self.assertLess(result["lower"],result["value"])
            self.assertLess(result["value"],result["upper"])
            if numerator == 6:
                self.assertLess(result["upper"],.7)
            else:
                self.assertGreater(result["lower"],.7)
        # Explicitly enumerate 4^4 draws, including repeated input pairs.
        pairs = [(7,10), (7,10), (20,20), (12,30)]
        distribution = sorted(study.F(sum(x for x, _ in row),sum(y for _, y in row))
                              for row in itertools.product(pairs, repeat=4))
        result = study.exact_step_ratio(pairs)
        self.assertEqual(result["fractions"],list(map(str,(distribution[6],study.F(46,70),distribution[-7]))))
        for bad in ([], [(0, 10)], [(9, 0)], [(True, 2)], [(1, 1)]*11):
            with self.assertRaises(ValueError):
                study.exact_step_ratio(bad)

    def test_restricted_mean_with_censoring(self):
        def trial(scores):
            rows = []
            panel = dict(n=512,passes=512,reward=0.,score=1.,contacts=8,residual=None)
            for i,s in enumerate(scores,1):
                rows.append(dict(steps=i*160,clock_ns=i*7,learner_ns=i,physics=i*12800,
                                 probe=i*12800,validation_steps=i*12800,development_steps=i*409600,
                                 copies=0,look=i,trajectory="t",weights="w",gpu_ns=0,
                                 development=dict(panel,score=s),test=panel,patch=panel,shift=panel))
            return dict(arm="E",seed=0,label="synthetic",observed=4,looks=rows)
        missed = trial([.60,.69,.71])
        attained = trial([.69,.99,.52])
        censored = study.stop(missed)
        actual = study.stop(attained)
        self.assertEqual(censored["crossing"],1)
        self.assertTrue(censored["censored"])
        self.assertEqual(censored["steps"],480)
        self.assertFalse(actual["censored"])
        self.assertEqual(actual["attainment"],2)
        self.assertEqual(actual["steps"],320)
        self.assertEqual(study.MEAN([actual["steps"],censored["steps"]]),400)
        self.assertEqual(actual["final_development"],.52)
        self.assertIsNone(study.at_time(attained, 6))
        self.assertEqual(study.at_time(attained, 14)["steps"],320)
        self.assertEqual(study.at_time(attained, 20)["steps"],320)
        self.assertEqual(censored["looks"][0]["units"],128)
        self.assertAlmostEqual(sum(p["alpha"] for p in censored["looks"]),.05*3/4)

    def test_potency_control_detected(self):
        self.assertTrue(study.potency()["detected"])
        self.assertEqual(study.potency()["ratio"]["value"], .7)
        # Pair-level censoring and unbalanced budgets must remain visible.
        m = study.interval([(1,1),(1,2),(3,1)],ratio=True)
        self.assertEqual(m["value"],5/4)
        self.assertLess(m["lower"],1)
        self.assertGreater(m["upper"],1)

    def test_arms_paired_same_seeds_and_addresses(self):
        for key in ("worlds","calibration","physics","development","shift","test","patch","validation"):
            p = dict(steps=160,physics=12800,probe=12800,worlds="a",calibration="b",
                     **{k:dict(worlds=k) for k in ("validation","development",*study.BATTERY)})
            row = dict(seed=1,design="synthetic",looks=[p])
            study.check_pair(row,row)
            changed = dict(row, looks=[dict(p, **{key:dict(worlds="unpaired")})])
            with self.assertRaises(ValueError):
                study.check_pair(row,changed)
            with self.assertRaises(ValueError):
                study.check_pair(row,dict(row,seed=7))
        for bad in ('{"seed":0,"seed":1}', '{"n":NaN}'):
            with self.assertRaises(ValueError):
                study.parse(bad)

    def test_registration_and_replay(self):
        full, reduced = study.register(False), study.register(True)
        self.assertNotEqual(full["registration"],reduced["registration"])
        self.assertFalse(full["gate_claimable"])
        self.assertEqual(study.preanalysis(full)["attainable_looks"],[1,2,3,4,5,6])
        self.assertEqual(study.preanalysis(reduced)["outcomes"],["mechanics"])
        with self.assertRaisesRegex(ValueError,"unreachable"):
            study.preanalysis(dict(full,development=4))
        row = dict(trace="original",clock_ns=7,looks=[dict(weights=8,ns=1)])
        same = dict(trace="original",clock_ns=4,looks=[dict(weights=8,ns=3)])
        self.assertEqual(study.deterministic(row),study.deterministic(same))
        same["looks"][0]["weights"] = 9
        self.assertNotEqual(study.deterministic(row),study.deterministic(same))


if __name__ == "__main__":
    unittest.main()
