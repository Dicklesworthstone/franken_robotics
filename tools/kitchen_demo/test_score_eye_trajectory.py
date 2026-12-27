import base64
import copy
import json
import math
import tempfile
import unittest
from pathlib import Path
from unittest.mock import Mock, patch

import numpy as np

from tools.kitchen_demo import score_eye_trajectory as eye


def recording():
    rgb = base64.b64encode(bytes(eye.RGB_BYTES)).decode()
    frames, labels = [], []
    for i in range(16):
        time, tick, t = i / 8, 4 * i, 2 + .128 * i
        frames.append(dict(exposure_tick=tick, capture_time_s=time, sensor_speed_mps=1., rgb_base64=rgb))
        labels.append(dict(robot_id="r", generation=2, world_build=1, t=t, x=0., y=0., yaw=0.,
                           exposure_tick=tick, capture_time_s=time, through_tick=tick+200, reading_dt_s=.032,
                           through_s=time+200/32, through_world_s=t+6.4, vx=0., vy=1., wz=0.,
                           future=[[0., j*.1, 0.] for j in range(1, 65)]))
    return dict(schema="frankenrobotics.kitchen.eye-trajectory.v1", robot_id="r", generation=2,
                source=dict(generation=2), input=dict(format="rgb8-top-down-row-major-base64", width=256,
                height=256, fps=8, frames=frames), world_safety=dict(source="frankensim-world",
                frame="forward-left-yaw at each input exposure", trajectory_dt_s=.1, horizon_s=6.4,
                camera_tick_dt_s=1/32, frames=labels), label=dict(origin=dict(exposure_tick=60,
                capture_time_s=15/8, x_m=0., y_m=0., yaw_rad=0.)))


def model(paths, mode):
    return dict(model_mode="badas3", initialization={"mode": "pretrained"}, speed_source="sensor",
                speed_mps=1., trajectory_dt_s=.1, trajectory_best_mode=mode, trajectory_xy=paths.tolist(),
                trajectory_mode_probs=[.1, .1, .2, .3, .2, .1], collision_risk=.25, risk_logit=-1.0986, speed_head_mps=.4)


class EyeTrajectoryTests(unittest.TestCase):
    def test_label_spec_is_preserved_and_must_agree_across_the_clip(self):
        row = recording()
        self.assertNotIn("label_spec", eye.load_clip(row).identity)
        spec = dict(id="kitchen-safety-labels/3", b3="a" * 64)
        frames = row["world_safety"]["frames"]
        for frame in frames:
            frame["label_spec"] = spec.copy()
        # Older captures have per-frame provenance only.
        self.assertEqual(eye.load_clip(row).identity["label_spec"], spec)
        row["label_spec"] = spec.copy()
        self.assertEqual(eye.load_clip(row).identity["label_spec"], spec)
        for index in (0, 7, 15):
            for change in (None, dict(id="kitchen-safety-labels/4"), dict(b3="b" * 64)):
                with self.subTest(index=index, change=change):
                    bad = copy.deepcopy(row)
                    frame = bad["world_safety"]["frames"][index]
                    if change is None:
                        del frame["label_spec"]
                    else:
                        frame["label_spec"].update(change)
                    with self.assertRaisesRegex(ValueError, "label specification"):
                        eye.load_clip(bad)
        row["label_spec"]["b3"] = "b" * 64
        with self.assertRaisesRegex(ValueError, "label specification"):
            eye.load_clip(row)
        for value in (None, {}, dict(spec, id="kitchen-safety-labels/0"), dict(spec, b3="x" * 64),
                      dict(spec, b3=["a" * 64]), dict(spec, b3="a" * 63)):
            row["label_spec"] = value
            for frame in frames:
                frame["label_spec"] = value
            with self.assertRaisesRegex(ValueError, "label specification"):
                eye.load_clip(row)

    def test_bumper_integrals_without_moving_fixture_metadata(self):
        row = recording()
        frames = row["world_safety"]["frames"]
        for frame in frames:
            frame.update(contact_n=2., contact_peak_n=25.)
        self.assertEqual(eye.load_clip(row).identity["bumper"], "substep-peak")
        for frame in frames:
            frame.update(contact_impulse_ns=.1, substep_s=.004)
        self.assertEqual(eye.load_clip(row).identity["bumper"], "substep-peak")
        for index in (0, 7, 15):
            for drop in (("contact_impulse_ns",), ("substep_s",), ("contact_impulse_ns", "substep_s")):
                with self.subTest(index=index, drop=drop):
                    bad = copy.deepcopy(row)
                    for key in drop:
                        del bad["world_safety"]["frames"][index][key]
                    with self.assertRaises(ValueError):
                        eye.load_clip(bad)
        for key, value in (("contact_impulse_ns", -1.), ("contact_impulse_ns", math.inf),
                           ("substep_s", 0.), ("substep_s", .04)):
            with self.subTest(key=key, value=value):
                bad = copy.deepcopy(row)
                bad["world_safety"]["frames"][7][key] = value
                with self.assertRaises(ValueError):
                    eye.load_clip(bad)
        for frame in frames:
            del frame["contact_peak_n"]
        with self.assertRaises(ValueError):
            eye.load_clip(row)

    def test_native_fixture_and_bumper_provenance_survive_scoring(self):
        row = recording()
        old = eye.load_clip(row)
        self.assertNotIn("moving_box_support", old.identity)
        self.assertNotIn("bumper", old.identity)
        world = row["world_safety"]
        physics = {"solver": "frankensim-world", "thread": "page", "fixture_geometry": "cad-twins",
                   "world_sha256": "a" * 64, "moving_box_support": False}
        row["source"]["world_physics"] = physics
        world.update(world_thread="page", fixture_geometry="cad-twins", moving_box_support=False)
        for frame in world["frames"]:
            frame.update(fixture_geometry="cad-twins", moving_box_support=False, contact_n=0.,
                         contact_peak_n=25., contact_impulse_ns=.1, substep_s=.004)
        measured = eye.load_clip(row)
        self.assertIs(measured.identity["moving_box_support"], False)
        self.assertEqual(measured.identity["world_sha256"], "a" * 64)
        self.assertEqual(measured.identity["fixture_geometry"], "cad-twins")
        self.assertEqual(measured.identity["bumper"], "substep-peak")
        np.testing.assert_array_equal(measured.pixels, old.pixels)
        np.testing.assert_array_equal(measured.actual_xy, old.actual_xy)
        self.assertEqual(measured.speed, old.speed)
        missing = copy.deepcopy(row)
        del missing["source"]["world_physics"]["world_sha256"]
        with self.assertRaisesRegex(ValueError, "world WASM digest"):
            eye.load_clip(missing)
        for field, value in [("world_sha256", "wrong"), ("moving_box_support", True), ("moving_box_support", 0)]:
            with self.subTest(field=field, value=value):
                bad = copy.deepcopy(row)
                bad["source"]["world_physics"][field] = value
                with self.assertRaises(ValueError):
                    eye.load_clip(bad)
        for field, value in [("moving_box_support", True), ("moving_box_support", 0), ("contact_n", 26.),
                             ("contact_peak_n", None), ("substep_s", -.1), ("contact_impulse_ns", -1.)]:
            with self.subTest(field=field, value=value):
                bad = copy.deepcopy(row)
                target = bad["world_safety"]["frames"][7]
                if value is None:
                    del target[field]
                else:
                    target[field] = value
                with self.assertRaises(ValueError):
                    eye.load_clip(bad)

    def test_hindsight_cannot_select_the_forecast_and_lateral_drift_is_scored(self):
        _, speed, truth, twist, identity, motion = eye.load_clip(recording())
        self.assertEqual(motion["motion_stratum"], "lateral")
        self.assertAlmostEqual(motion["future_body_lateral_travel_m"], 6.4)
        self.assertEqual(identity["exposure_tick"], 60)
        paths = np.tile(truth, (6, 1, 1))
        paths[3, :, 0] += np.arange(1, 65)*.1
        scores = eye.score(model(paths, 3), speed, truth, twist)
        self.assertEqual(scores["selected_mode"], 3)
        self.assertAlmostEqual(scores["selected_mean_displacement_error_m"], 3.25)
        self.assertAlmostEqual(scores["selected_final_displacement_error_m"], 6.4)
        self.assertEqual(scores["hindsight_min_mean_error_mode"], 0)
        self.assertAlmostEqual(scores["hindsight_min_mean_displacement_error_m"], 0.)
        self.assertAlmostEqual(scores["constant_body_twist_mean_displacement_error_m"], 0.)

    def test_constant_body_twist_turns_forward_left_and_in_place(self):
        t = np.arange(1, 65)*.1
        for vx, vy, w in ((.5,-.3,-1.), (0.,0.,2.)):
            truth = np.column_stack(((np.sin(w*t)*vx - (1-np.cos(w*t))*vy) / w,
                                     ((1-np.cos(w*t))*vx + np.sin(w*t)*vy) / w))
            result = model(np.zeros((6,64,2)), 5)
            out = eye.score(result, 1., truth, (vx,vy,w))
            self.assertLess(out["constant_body_twist_final_displacement_error_m"], 1e-10)
            self.assertLess(out["constant_body_twist_mean_displacement_error_m"], 1e-10)

    def test_infer_receives_only_pixels_and_final_odometry(self):
        a = recording()
        b = copy.deepcopy(a)
        b["world_safety"]["frames"][-1]["future"][-1] = [-10., 15., 2.]
        payloads = []
        for row in (a, b):
            pixels, speed, *_ = eye.load_clip(row)
            proc, client = Mock(), Mock()
            proc.return_value = {"pixel_values_videos": Mock(numpy=lambda: pixels)}
            client.stage_array.return_value = {"name": "eye.npy"}
            eye.forecast(client, proc, pixels, speed, "eye")
            self.assertEqual(proc.call_args.args, (pixels,))
            client.stage_array.assert_called_once_with("eye.npy", pixels)
            request = client.request.call_args.kwargs
            self.assertEqual(request["params"], {"init":"pretrained","init_seed":"0","seed":"1","tap_layers":[],
                                                 "sensor_speed_mps":1.})
            self.assertEqual(request["inputs"], [{"name":"eye.npy"}])
            payloads.append((pixels, request))
        np.testing.assert_array_equal(payloads[0][0], payloads[1][0])
        self.assertEqual(payloads[0][1], payloads[1][1])

    def test_patrol_family_member_joins_the_window_identity(self):
        row = recording()
        self.assertNotIn("patrol_seed", eye.load_clip(row).identity)
        row["source"]["patrol_world"] = dict(seed=7, family_sha256="c" * 64, active_hazards=["wet_floor"])
        identity = eye.load_clip(row).identity
        self.assertEqual((identity["patrol_seed"], identity["patrol_family_sha256"], identity["active_hazards"]),
                         (7, "c" * 64, ["wet_floor"]))
        row["source"]["patrol_world"]["seed"] = None
        self.assertIsNone(eye.load_clip(row).identity["patrol_seed"])
        row["source"]["patrol_world"] = dict(family_sha256="c" * 64)
        self.assertIsNone(eye.load_clip(row).identity["patrol_seed"])
        for bad in (dict(seed=-1, family_sha256="c" * 64), dict(seed=1, family_sha256="short"), "seed"):
            row["source"]["patrol_world"] = bad
            with self.subTest(bad=bad), self.assertRaises(ValueError):
                eye.load_clip(row)

    def test_rounded_clock_accepts_whole_periods_and_rejects_discontinuities(self):
        row = recording()
        self.assertEqual(eye.load_clip(row).identity["world_clock"], "fixed")

        def at(tick):
            return 2 + ((125*tick + 8)//16) / 250

        for label in row["world_safety"]["frames"]:
            tick = label["exposure_tick"]
            end = tick + 205
            label.update(world_clock="rounded-4ms", t=at(tick), through_tick=end, through_s=end/32,
                         through_world_s=at(end), reading_dt_s=at(end)-at(end-1))
        self.assertEqual(eye.load_clip(row).identity["world_clock"], "rounded-4ms")
        for bad in [dict(world_clock="fixed"), dict(world_clock=None), dict(through_tick=204),
                    dict(reading_dt_s=.028), dict(through_world_s=at(205)+.004)]:
            clip = copy.deepcopy(row)
            clip["world_safety"]["frames"][0].update(bad)
            with self.subTest(bad=bad), self.assertRaises(ValueError):
                eye.load_clip(clip)
        for i in [0, 8]:
            clip = copy.deepcopy(row)
            clip["world_safety"]["frames"][i].pop("world_clock")
            with self.assertRaises(ValueError):
                eye.load_clip(clip)
        row["world_safety"]["frames"][8]["t"] -= .004
        row["world_safety"]["frames"][8]["through_world_s"] -= .004
        with self.assertRaisesRegex(ValueError, "discontinuous"):
            eye.load_clip(row)

    def test_speed_provenance_signed_error_and_strict_default(self):
        row = recording()
        for fields in ({}, {"speed_source": "ground-truth"}):
            row["source"].update(fields)
            clip = eye.load_clip(row)
            self.assertEqual(clip.identity["speed_source"], "ground-truth")
            self.assertEqual(clip.identity["speed_mae_mps"], 0.)
            row["input"]["frames"][7]["sensor_speed_mps"] = .1
            with self.assertRaisesRegex(ValueError, "odometry mismatch"):
                eye.load_clip(row)
            row["input"]["frames"][7]["sensor_speed_mps"] = 1.
        row["source"].update(speed_source="odometry", speed_estimator="stance-foot",
                             speed_noise_seed=0, speed_noise_std_mps=.2)
        row["input"]["frames"][1]["sensor_speed_mps"] = .75
        row["input"]["frames"][-1]["sensor_speed_mps"] = 1.5
        clip = eye.load_clip(row)
        self.assertEqual(clip.speed, 1.5)
        self.assertEqual(clip.twist, (0., 1., 0.))
        self.assertEqual(clip.identity["speed_error_mps"], .5)
        self.assertEqual(clip.identity["speed_mae_mps"], .75/16)
        self.assertEqual(clip.identity["speed_readings"][1],
                         dict(exposure_tick=4, sensor_mps=.75, truth_mps=1., error_mps=-.25))
        for change in [dict(speed_source=None), dict(speed_source="ground-truth"), dict(speed_noise_seed=True),
                       dict(speed_noise_seed=1), dict(speed_noise_std_mps=-1), dict(speed_estimator="wheel"),
                       dict(speed_noise_std_mps=float("nan"))]:
            with self.subTest(change=change), self.assertRaises(ValueError):
                eye.load_clip({**row, "source": {**row["source"], **change}})
        row["input"]["frames"][0]["sensor_speed_mps"] = -.01
        with self.assertRaises(ValueError):
            eye.load_clip(row)

    def test_speed_comparison_uses_selected_error_and_handles_perfect_reference(self):
        clip = eye.load_clip(recording())
        paths = np.tile(clip.actual_xy, (6, 1, 1))
        paths[1, :, 0], paths[2, :, 0] = 1., 2.
        scores = [eye.score(model(paths, i), clip.speed, clip.actual_xy, clip.twist) for i in range(3)]
        pair = eye.compare_speed(scores[1], scores[2])
        self.assertEqual(pair["truth_selected_mode"], 2)
        self.assertEqual(pair["selected_mean_error_change_m"], -1.)
        self.assertEqual(pair["selected_mean_error_change_fraction"], -.5)
        self.assertIsNone(eye.compare_speed(scores[1], scores[0])["selected_mean_error_change_fraction"])

    def test_mismatched_exposures_native_clock_and_bad_odometry_are_rejected(self):
        mutations = [
            (("world_safety","frames",0,"robot_id"), "other"),
            (("world_safety","frames",4,"generation"), 1),
            (("world_safety","frames",2,"world_build"), 2),
            (("input","frames",3,"exposure_tick"), 13),
            (("world_safety","frames",15,"through_world_s"), 7.),
            (("world_safety","frames",7,"through_tick"), 229),
            (("world_safety","frames",15,"future"), [[0,0,0]]*63),
            (("input","frames",9,"rgb_base64"), "AA=="),
            (("input","frames",8,"sensor_speed_mps"), .2),
            (("label","origin","yaw_rad"), .3),
            (("world_safety","trajectory_dt_s"), .125),
        ]
        for path, value in mutations:
            with self.subTest(path=path):
                row = recording()
                parent = row
                for key in path[:-1]:
                    parent = parent[key]
                parent[path[-1]] = value
                with self.assertRaises(ValueError):
                    eye.load_clip(row)

    def test_native_head_refuses_wrong_mode_rate_shape_and_initialization(self):
        truth = np.zeros((64, 2))
        for key, value in [("trajectory_dt_s", .125), ("trajectory_best_mode", True), ("trajectory_best_mode", 6),
                           ("trajectory_xy", [[[0.,0.]]*63]*6), ("speed_source", "model"),
                           ("initialization", {"mode":"random"}), ("trajectory_xy", [[[math.nan,0.]]*64]*6),
                           ("collision_risk", 1.5), ("collision_risk", math.nan), ("trajectory_mode_probs", [.5]*5),
                           ("speed_head_mps", -1.)]:
            result = model(np.zeros((6,64,2)), 3)
            result[key] = value
            with self.subTest(key=key), self.assertRaises(ValueError):
                eye.score(result, 1., truth, (1.,0.,0.))

    def test_jsonl_stream_limits_invalid_lines_and_empty_input(self):
        with tempfile.TemporaryDirectory() as scratch:
            path = Path(scratch) / "eyes.jsonl"
            path.write_text(json.dumps(recording())+"\n{}\n")
            it = eye.rows([path])
            self.assertEqual(next(it)[0].shape, (16,256,256,3))
            with self.assertRaisesRegex(ValueError, "eyes.jsonl:2"):
                next(it)
            with patch.object(eye, "MAX_ROW", 64), self.assertRaisesRegex(ValueError, "eyes.jsonl:1"):
                next(eye.rows([path]))
            with patch.object(eye, "MAX_CLIPS", 1):
                it = eye.rows([path])
                next(it)
                with self.assertRaisesRegex(ValueError, "batch exceeds"):
                    next(it)
            path.write_bytes(b"")
            with self.assertRaisesRegex(ValueError, "empty"):
                next(eye.rows([path]))


def window(selected_mean, selected_final, baseline_mean, baseline_final, stratum="straight"):
    return dict(selected_mean_displacement_error_m=selected_mean, selected_final_displacement_error_m=selected_final,
                constant_body_twist_mean_displacement_error_m=baseline_mean,
                constant_body_twist_final_displacement_error_m=baseline_final, motion_stratum=stratum)


class ConstantTwistComparisonTests(unittest.TestCase):
    def test_baseline_columns_and_paired_outcomes_on_hand_built_paths(self):
        t = np.arange(1, 65) * .1
        truth = np.column_stack((.3 * t, np.zeros(64)))      # straight ahead at 0.3 m/s
        paths = np.zeros((6, 64, 2))
        paths[2] = np.column_stack((.2 * t, np.zeros(64)))   # BADAS selects a slower straight path
        out = eye.score(model(paths, 2), 1., truth, (.25, 0., 0.))  # constant twist at 0.25 m/s
        self.assertAlmostEqual(out["selected_final_displacement_error_m"], .64)
        self.assertAlmostEqual(out["constant_body_twist_final_displacement_error_m"], .32)
        self.assertAlmostEqual(out["selected_mean_displacement_error_m"], .1 * 3.25)
        self.assertAlmostEqual(out["constant_body_twist_mean_displacement_error_m"], .05 * 3.25)
        np.testing.assert_allclose(out["constant_body_twist_endpoint_forward_left_m"], [1.6, 0.], atol=1e-12)
        self.assertAlmostEqual(out["final_error_minus_constant_twist_m"], .32)
        self.assertAlmostEqual(out["mean_error_minus_constant_twist_m"], .05 * 3.25)
        self.assertEqual((out["badas_vs_constant_twist_final"], out["badas_vs_constant_twist_mean"]), ("loss", "loss"))
        self.assertEqual((out["collision_risk"], out["risk_logit"], out["speed_head_mps"]), (.25, -1.0986, .4))
        self.assertEqual(out["selected_mode_probability"], .2)
        self.assertAlmostEqual(out["predicted_final_heading_rad"], 0.)
        self.assertEqual(out["constant_body_twist_final_turn_rad"], 0.)
        paths[2] = truth
        out = eye.score(model(paths, 2), 1., truth, (.25, 0., 0.))
        self.assertEqual((out["badas_vs_constant_twist_final"], out["badas_vs_constant_twist_mean"]), ("win", "win"))
        out = eye.score(model(paths, 2), 1., truth, (.3, 0., 0.))
        self.assertEqual(out["badas_vs_constant_twist_final"], "tie")

    def test_exact_sign_test_arithmetic(self):
        self.assertEqual(eye.sign_test(0, 6), 2 / 64)
        self.assertEqual(eye.sign_test(6, 0), 2 / 64)
        self.assertEqual(eye.sign_test(1, 5), 2 * 7 / 64)
        self.assertEqual(eye.sign_test(3, 3), 1.)
        self.assertEqual(eye.sign_test(0, 0), 1.)
        # 100 windows, 40 wins: 2 * P(X <= 40), X ~ Bin(100, 1/2).
        self.assertAlmostEqual(eye.sign_test(40, 60), 2 * sum(math.comb(100, k) for k in range(41)) / 2**100, places=15)
        self.assertAlmostEqual(eye.sign_test(40, 60), .056887933640980, places=12)
        # Large batches (> 1024 windows, e.g. 3 robots x 36 windows x 10 seeds = 1080) must not overflow float.
        self.assertEqual(eye.sign_test(540, 540), 1.)
        p_1080 = eye.sign_test(580, 500)
        self.assertTrue(math.isfinite(p_1080) and 0.01 < p_1080 < 0.02)
        p_2000 = eye.sign_test(1050, 950)
        # Exact normal approx: z = (1050 - 1000 - 0.5) / sqrt(500) = 2.2137 -> two-sided p ~= 0.02685.
        self.assertAlmostEqual(p_2000, 0.02684, places=3)

    def test_clopper_pearson_interval(self):
        low, high = eye.clopper_pearson(0, 10)
        self.assertEqual(low, 0.)
        self.assertAlmostEqual(high, 1 - .025 ** .1, places=10)
        low, high = eye.clopper_pearson(10, 10)
        self.assertAlmostEqual(low, .025 ** .1, places=10)
        self.assertEqual(high, 1.)
        low, high = eye.clopper_pearson(5, 10)
        self.assertAlmostEqual(low, .187086, places=6)
        self.assertAlmostEqual(high, .812914, places=6)
        self.assertEqual(eye.clopper_pearson(0, 0), [0., 1.])
        # Large batches (> 1000 windows) stay exact and fast without integer-to-float overflow.
        low, high = eye.clopper_pearson(540, 1080)
        self.assertAlmostEqual(low, 0.46974, places=4)
        self.assertAlmostEqual(high, 0.53026, places=4)
        low, high = eye.clopper_pearson(0, 2000)
        self.assertEqual(low, 0.)
        self.assertAlmostEqual(high, 1 - .025 ** (1 / 2000), places=10)
        low, high = eye.clopper_pearson(2000, 2000)
        self.assertAlmostEqual(low, .025 ** (1 / 2000), places=10)
        self.assertEqual(high, 1.)
        with self.assertRaises(ValueError):
            eye.clopper_pearson(3, 2)
        for bad_alpha in (0., 1., -0.05, math.nan, math.inf, True):
            with self.subTest(alpha=bad_alpha), self.assertRaises(ValueError):
                eye.clopper_pearson(5, 10, alpha=bad_alpha)

    def test_motion_strata_of_hand_built_futures(self):
        t = np.arange(1, 65) * .1
        zero = np.zeros(64)
        straight = np.column_stack((.3 * t, zero, zero))
        sidestep = np.column_stack((.1 * t, .1 * t, zero))
        w = .2
        arc = np.column_stack((np.sin(w * t) / w * .3, (1 - np.cos(w * t)) / w * .3, w * t))
        in_place = np.column_stack((zero, zero, .5 * t))
        waiting = np.column_stack((.01 * t, zero, zero))
        for future, stratum in ((straight, "straight"), (sidestep, "lateral"), (arc, "turning"),
                                (in_place, "turning"), (waiting, "stationary")):
            with self.subTest(stratum=stratum):
                self.assertEqual(eye.motion_profile(future)["motion_stratum"], stratum)
        profile = eye.motion_profile(arc)
        self.assertAlmostEqual(profile["future_path_length_m"], 1.92, places=3)
        self.assertLess(profile["future_body_lateral_travel_m"], 1e-3)  # a unicycle arc has no sideways travel
        self.assertAlmostEqual(profile["future_max_abs_turn_rad"], 1.28)
        self.assertAlmostEqual(eye.motion_profile(sidestep)["future_body_lateral_travel_m"], .64)
        self.assertAlmostEqual(eye.motion_profile(arc)["future_final_turn_rad"], 1.28)

    def test_final_heading_of_a_predicted_path(self):
        t = np.arange(1, 65) * .1
        w = .2
        arc = np.column_stack((np.sin(w * t) / w * .3, (1 - np.cos(w * t)) / w * .3))
        # The last 0.1 s chord of a circular arc points half a step behind the final tangent.
        self.assertAlmostEqual(eye.final_heading(arc), w * (6.4 - .05), places=6)
        loop = np.column_stack((np.sin(1.2 * t) / 1.2, (1 - np.cos(1.2 * t)) / 1.2))  # turns 7.68 rad, unwrapped
        self.assertAlmostEqual(eye.final_heading(loop), 1.2 * (6.4 - .05), places=6)
        stops = arc.copy()
        stops[40:] = stops[39]
        self.assertAlmostEqual(eye.final_heading(stops), w * (4. - .05), places=6)
        self.assertEqual(eye.final_heading(np.zeros((64, 2))), 0.)
        out = eye.score(model(np.tile(arc, (6, 1, 1)), 0), 1., arc, (.3, 0., w))
        self.assertAlmostEqual(out["constant_body_twist_final_turn_rad"], 1.28)

    def test_summary_pools_and_stratifies(self):
        rows = [window(.5, 1.1, .3, .7), window(.4, 1.2, .4, .7, "turning"), window(.2, .3, .3, .6, "turning"),
                window(.6, 1., .5, .9, "lateral")]
        summary = eye.summarize(rows)
        self.assertEqual(summary["windows"], 4)
        final, mean = summary["final"], summary["mean"]
        self.assertEqual((final["wins"], final["losses"], final["ties"]), (1, 3, 0))
        self.assertEqual((mean["wins"], mean["losses"], mean["ties"]), (1, 2, 1))
        self.assertEqual(final["sign_test_p_two_sided"], 2 * 5 / 16)
        self.assertEqual(mean["sign_test_p_two_sided"], 1.)
        self.assertAlmostEqual(final["badas_win_rate"], .25)
        self.assertAlmostEqual(final["median_badas_error_m"], 1.05)
        self.assertAlmostEqual(final["median_constant_twist_error_m"], .7)
        self.assertAlmostEqual(final["median_error_minus_constant_twist_m"], .25)
        self.assertEqual(sorted(summary["strata"]), ["lateral", "straight", "turning"])
        turning = summary["strata"]["turning"]
        self.assertEqual((turning["windows"], turning["final"]["wins"], turning["final"]["losses"]), (2, 1, 1))
        self.assertAlmostEqual(turning["final"]["median_error_minus_constant_twist_m"], (.5 - .3) / 2)

    def test_summarize_reads_recorded_scores_and_skips_summaries(self):
        with tempfile.TemporaryDirectory() as scratch:
            path = Path(scratch) / "scores.jsonl"
            old = {k: v for k, v in window(.61, 1.12, .34, .67).items() if k != "motion_stratum"}
            path.write_text("\n".join(json.dumps(r) for r in (old, eye.summarize([old]), window(.3, .5, .4, .9))) + "\n")
            rows = eye.scored([path])
            self.assertEqual(len(rows), 2)
            summary = eye.summarize(rows)
            self.assertEqual(sorted(summary["strata"]), ["straight", "unrecorded"])
            self.assertEqual((summary["final"]["wins"], summary["final"]["losses"]), (1, 1))
            path.write_text(json.dumps({"selected_final_displacement_error_m": 1.}) + "\n")
            with self.assertRaisesRegex(ValueError, "scores.jsonl:1"):
                eye.scored([path])
