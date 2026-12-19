"""Unscored mechanics, gradient, schedule and falsifier checks. No training."""

import copy
import hashlib
import json
from pathlib import Path
import sys
import unittest

import numpy as np

sys.path.insert(0, str(Path(__file__).resolve().parent))
from analysis import affordable, milestone, paired, read_run, validate_curve, verdict
from pilot import ARMS, COUNT, HORIZON, LOOKS, SEEDS, reached, schedule, streams
from policy import ACTIONS, FLIP, INPUTS, MECH, MIRROR, OBS, RHO, UPDATES, Policy, distance, objective, reynolds
from robot import Quadruped, World, teacher, world


class GeometryTests(unittest.TestCase):
    def test_mechanical_four_sensing_two(self):
        q = Quadruped()
        self.assertEqual((q.m.nq, q.m.nv, q.m.nu), (19, 18, 12))
        self.assertEqual(tuple(q.m.opt.gravity), (0., 0., -9.81))
        feet = q.m.body_pos[2:, :2]
        for g in MECH:
            x, y = RHO[g][2].sign[:2]
            np.testing.assert_array_equal(feet * [x, y], feet[np.arange(4) ^ g])
            self.assertEqual(x == 1, g in OBS)
        beam = q.m.site("lidar")
        self.assertGreater(beam.pos[0], 0)
        self.assertEqual(beam.pos[1], 0)
        s = World(3.6, .07, -.22, .72, .97, 1)
        a = q.reset(s)
        self.assertEqual(len(q.support()), 4)
        b = q.reset(s.mirror())
        np.testing.assert_allclose(MIRROR(a), b, atol=1e-12)
        np.testing.assert_allclose(FLIP(teacher(a)), teacher(b), atol=1e-12)
        self.assertGreater(np.linalg.norm(RHO[2][2](teacher(a)) - teacher(RHO[2][0](a))), .1)

    def test_gait_maps_an_unscored_actuator_pulse_to_its_mirror(self):
        # One half-stride, no policy, training label or performance score.
        # Check signs, leg ordering, contact, base rates and sensor dimensions.
        q = Quadruped()
        s = World(3.25, .05, .2, .85, .9, 1)
        pulse = np.linspace(-.1, .2, ACTIONS)
        q.reset(s)
        a, _, fall_a, *_ = q.step(pulse)
        # Derived body position and integrated position must share a timestamp.
        np.testing.assert_array_equal(q.d.xpos[q.torso], q.d.qpos[:3])
        q.reset(s.mirror())
        b, _, fall_b, *_ = q.step(FLIP(pulse))
        self.assertFalse(fall_a or fall_b)
        np.testing.assert_allclose(MIRROR(a), b, rtol=0., atol=1e-8)
        with self.assertRaises(ValueError):
            q.step(np.full(ACTIONS, np.nan))

    def test_reynolds_projection_idempotent(self):
        rng = np.random.default_rng(45)
        w = rng.normal(size=(4, 4))
        mirror = np.eye(4)[[1, 0, 3, 2]]
        def project(a):
            return (a + np.einsum("ij,jk,kl->il", mirror, a, mirror))/2
        np.testing.assert_allclose(project(project(w)), project(w), atol=1e-15)
        base = Policy(477, "raw").weights
        for g in MECH:
            for h in MECH:
                for left, right, pair in zip(RHO[g], RHO[h], RHO[g ^ h], strict=True):
                    x = rng.normal(size=len(left.sign))
                    np.testing.assert_array_equal(left(right(x)), pair(x))
        for group in (OBS, MECH):
            one = reynolds(base, group)
            self.assertLess(distance(one, reynolds(one, group)), 1e-14)
        for arm in ("equivariant", "oversized"):
            net = Policy(477, arm)
            self.assertLess(net.equivariance(), 2e-12)
            net.weights[3][0] = .3
            with self.assertRaises(ValueError):
                net.equivariance()

    def test_gradient_both_views(self):
        rng = np.random.default_rng(612)
        x = rng.normal(size=(7, INPUTS))
        y = rng.normal(size=(7, ACTIONS))
        params = Policy(253, "raw").weights
        for augment in (False, True):
            _, grad = objective(params, x, y, augment)
            direction = [rng.normal(size=p.shape) for p in params]
            def loss(t):
                trial = [p + t*d for p, d in zip(params, direction, strict=True)]
                return objective(trial, x, y, augment)[0]
            delta = (loss(1e-6) - loss(-1e-6)) / 2e-6
            analytic = sum(float(np.sum(d*g)) for d, g in zip(direction, grad, strict=True))
            self.assertAlmostEqual(delta, analytic, places=7)


class AnalysisTests(unittest.TestCase):
    def test_schedule_and_split(self):
        rows = schedule()
        self.assertEqual(len(set(rows)), 22)
        self.assertEqual({(a, s) for a in ARMS for s in SEEDS}, set(rows[:20]))
        seen = set()
        for split in ("train", "look", "final", "shift", "patch"):
            for i in range(COUNT):
                a, b = streams(SEEDS[0], split, 0, i)
                spec = world(a, split)
                self.assertNotIn(spec, seen)
                self.assertNotIn(spec.mirror(), seen)
                seen.add(spec)
                again, noise = streams(SEEDS[0], split, 0, i)
                self.assertEqual(spec, world(again, split))
                self.assertEqual(b.normal(), noise.normal())

    def test_falsifier_reading_equiv(self):
        self.assertFalse(reached(51))
        self.assertTrue(reached(52))
        for step, margin, expected in [(.62,.02,"rejected"),(.70,.1,"rejected"),
                                       (.75,.01,"holds"),(.62,-.01,"holds")]:
            self.assertEqual(verdict(step, margin, complete=True, controls=True, censored=False,
                                     ceiling_reached=False), "falsifier-"+expected)
        cfg = dict(complete=True, controls=True, censored=False, ceiling_reached=False)
        for key in cfg:
            self.assertEqual(verdict(.62,.1, **{**cfg, key: not cfg[key]}), "inconclusive")
        self.assertEqual(verdict(.62,0., **cfg), "inconclusive")
        curve = [dict(steps=10*i, wall_ns=i*50, cpu_ns=i*30, episodes=i,
                      attained=False, look=dict(passes=48)) for i in LOOKS]
        self.assertEqual(milestone(curve)["steps"], 640)
        self.assertTrue(milestone(curve)["censored"])
        self.assertIsNone(affordable(curve,49))
        self.assertEqual(affordable(curve,50)["steps"], 10)
        self.assertEqual(affordable(curve,60,"cpu_ns")["steps"],20)
        with self.assertRaises(ValueError):
            affordable(curve, -1)
        stats = paired([1.,2.,3.,4.,5.], [2.,4.,6.,8.,10.], True)
        self.assertEqual(stats, dict(value=.5, interval=[.5,.5]))
        with self.assertRaises(ValueError):
            paired([1.]*4,[1.]*5)

    def test_coverage_rejects_invalid_measurements(self):
        # Schema fixtures only. No simulated result is supplied to the pilot.
        def panel(split, batch=0):
            return dict(split=split, batch=batch, n=COUNT, passes=52, commands=COUNT*HORIZON,
                        cpu_ns=7, wall_ns=9, falls=0, slides=10, saturations=1, left_contacts=1,
                        inference_ns=2, mean_absolute_error=[.10, .12, .20],
                        trace=hashlib.sha256(split.encode()).hexdigest(), mean_return=.5, returns=[.5]*COUNT)
        curve, views = [], 0
        for i, n in enumerate(LOOKS,1):
            views += n*HORIZON*UPDATES
            curve.append(dict(episodes=n, steps=n*HORIZON, model="a"*64, source="b"*64,
                              defect=1e-16, wall_ns=i*30, cpu_ns=i*20, training_ns=7, collection_ns=5,
                              audit_ns=i, validation_ns=i*9, look=panel("look",n), test=panel("final"),
                              train_views=views, backwards=views, synthetic=0, virtual_unique=0, attained=True))
        result = dict(curve=curve, patch=panel("patch"), shift=panel("shift"),
                      initial="a"*64, initial_defect=0., setup_ns=4)
        validate_curve("equivariant", result)
        for change in (lambda r: r["curve"].pop(), lambda r: r["curve"][0].update(synthetic=1),
                       lambda r: r["curve"][3].update(defect=float("nan")),
                       lambda r: r["curve"][1].update(attained=False),
                       lambda r: r["curve"][1].update(wall_ns=8),
                       lambda r: r["curve"][1]["look"].update(inference_ns=10),
                       lambda r: r["patch"].update(mean_absolute_error=[0., 0., float("inf")]),
                       lambda r: r.update(patch=panel("train"))):
            corrupted = copy.deepcopy(result)
            change(corrupted)
            with self.assertRaises(ValueError):
                validate_curve("equivariant", corrupted)

    def test_launch_rows_cover_runs(self):
        protocol = "a"*64
        class Stream:
            def __init__(self):
                self.run = dict(schema="frob.equiv-run/1", pilot="PILOT-EQUIV-01", protocol=protocol,
                                device=0, arm="nulls", seed=SEEDS[0], token="unit", physical_steps_per_episode=920,
                                total_ns=13000)
                self.meter = dict(schema="frob.envelope_meter/1", metered_pilot=self.run["pilot"],
                                  token="unit", devices=[0], scope="gate:KILL-EQUIV", request="R15",
                                  outcome="completed", class_of_record="E1", machine="unit", wall_us=20,
                                  job=("uv run --offline --isolated --no-project --no-build --python 3.12 "
                                       "--with numpy==2.2.6 --with mujoco==3.2.7 -- python -I -B "
                                       "tools/pilots/cortex_equiv/pilot.py run nulls 40217"),
                                  device_us=20, before_device_us=0, after_device_us=20, core_us=10,
                                  core_seconds=.00001, device_seconds=.00002, peak_memory_bytes=150000,
                                  demand=dict(scope="gate:KILL-EQUIV",machine="unit",devices=[0],cores=3,
                                              memory_bytes=5*2**30,wall_s_upper=1200))

            def read_text(self):
                return json.dumps(self.run) + ("\n"+json.dumps(self.meter) if self.meter else "")
        stream = Stream()
        read_run(stream,"nulls",SEEDS[0],protocol)
        for invalid in (dict(token="other"),dict(scope="gate:OTHER"),dict(request="R29"),dict(job="other"),
                        dict(outcome="unsettled"),dict(device_us=100),dict(devices=[1]),None):
            stream = Stream()
            stream.meter = stream.meter | invalid if invalid else None
            with self.assertRaises(ValueError):
                read_run(stream,"nulls",SEEDS[0],protocol)


if __name__ == "__main__":
    unittest.main(verbosity=2)
