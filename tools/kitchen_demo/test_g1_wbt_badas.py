import hashlib
import json
import math
import shutil
import subprocess
import tempfile
import unittest
from fractions import Fraction
from pathlib import Path

import numpy as np

from tools.kitchen_demo import g1_wbt_badas as g


def twist_track(vx, vy, wz, seconds=20., fps=30, yaw0=.3, origin=(1., -2.)):
    """Per-frame world xy and yaw of a body holding a constant body twist (exact integration)."""
    t = np.arange(int(seconds * fps) + 1) / fps
    yaw = yaw0 + wz * t
    if abs(wz) < 1e-12:
        fx, fy = vx * t, vy * t
    else:
        fx = (np.sin(wz * t) * vx - (1 - np.cos(wz * t)) * vy) / wz
        fy = ((1 - np.cos(wz * t)) * vx + np.sin(wz * t) * vy) / wz
    c, s = math.cos(yaw0), math.sin(yaw0)
    return np.column_stack((origin[0] + c * fx - s * fy, origin[1] + s * fx + c * fy)), yaw


class WindowCutterTests(unittest.TestCase):
    def test_anchors_inputs_and_frame_selection(self):
        windows = g.cut_windows(1971)  # 65.7 s at 30 fps
        self.assertEqual([w["anchor_s"] for w in windows], [2., 10.5, 19., 27.5, 36., 44.5, 53.])
        first = windows[0]
        self.assertEqual(first["input_times_s"], [i / 8 + .125 for i in range(16)])
        # Nearest frame, round half up: 0.125 s = frame 3.75 -> 4; 1.75 s = 52.5 -> 53; 2.0 s -> 60.
        self.assertEqual(first["frames"][0], 4)
        self.assertEqual(first["frames"][13], 53)
        self.assertEqual(first["frames"][-1], 60)
        for w in windows:
            steps = np.diff(w["frames"])
            self.assertTrue(set(steps.tolist()) <= {3, 4})
            self.assertTrue(all(abs(f / 30 - t) <= 1 / 60 + 1e-12 for f, t in zip(w["frames"], w["input_times_s"])))
            self.assertEqual(w["frames"][-1], round(w["anchor_s"] * 30))

    def test_future_must_be_recorded(self):
        self.assertEqual(g.cut_windows(252), [])          # 8.367 s: 2.0 + 6.4 does not fit
        self.assertEqual([w["anchor_s"] for w in g.cut_windows(253)], [2.])  # 8.4 s exactly
        self.assertEqual(len(g.cut_windows(253 + 255)), 2)  # 8.5 s more fits the second anchor
        with self.assertRaises(ValueError):
            g.cut_windows(1000, first_anchor_s=Fraction(1))  # its first input would precede the episode

    def test_episode_windows_rejects_misaligned_and_negative_timestamps(self):
        key = f"videos/{g.VIDEO}/from_timestamp"
        for k in (0, 1, 10, 300):
            ep = {"episode_index": 0, "length": 253, key: k / g.FPS}
            wins = list(g.episode_windows(ep))
            self.assertEqual(len(wins), 1)
            self.assertEqual(wins[0]["video_frames"][0], k + wins[0]["frames"][0])
        for bad in (0.5 / g.FPS, 1.016333, 10.1 / g.FPS, -1 / g.FPS, float("nan"), float("inf"), True):
            with self.subTest(from_timestamp=bad), self.assertRaises(ValueError):
                list(g.episode_windows({"episode_index": 0, "length": 253, key: bad}))


class LabelTests(unittest.TestCase):
    def test_constant_twist_labels_are_exact_on_the_frame_grid(self):
        vx, vy, wz = .3, -.1, .4
        xy, yaw = twist_track(vx, vy, wz)
        labels = g.window_labels(xy, yaw, np.full(len(yaw), .2), 2.)
        t = np.arange(1, 65) * .1
        path = np.column_stack(((np.sin(wz * t) * vx - (1 - np.cos(wz * t)) * vy) / wz,
                                ((1 - np.cos(wz * t)) * vx + np.sin(wz * t) * vy) / wz))
        np.testing.assert_allclose(labels["path"], path, atol=1e-12)
        np.testing.assert_allclose(labels["turn"], wz * t, atol=1e-12)
        np.testing.assert_allclose(labels["torso_turn"], wz * t, atol=1e-12)  # a fixed waist adds nothing
        self.assertAlmostEqual(labels["twist"][2], wz, places=12)
        # A 0.1 s chord of the arc: speed within (w dt)^2 / 24 of the true speed, direction half a step back.
        speed = math.hypot(vx, vy)
        self.assertAlmostEqual(labels["v0"], speed * math.sin(wz * .05) / (wz * .05), places=12)
        chord = math.atan2(vy, vx) - wz * .05
        self.assertAlmostEqual(math.atan2(labels["twist"][1], labels["twist"][0]), chord, places=12)
        self.assertEqual(labels["future"].shape, (64, 3))

    def test_waist_yaw_moves_the_torso_heading_only(self):
        xy, yaw = twist_track(.2, 0., 0.)
        waist = np.linspace(0., .6, len(yaw))
        labels = g.window_labels(xy, yaw, waist, 2.)
        waist_rate = .6 / (len(yaw) - 1) * 30
        np.testing.assert_allclose(labels["turn"], 0., atol=1e-12)
        np.testing.assert_allclose(labels["torso_turn"], waist_rate * np.arange(1, 65) * .1, atol=1e-12)
        self.assertAlmostEqual(labels["twist"][2], 0., places=12)
        self.assertAlmostEqual(labels["torso_wz"], waist_rate, places=12)
        torso_scores = g.heading_scores(np.zeros(64), labels["torso_wz"], labels["torso_turn"])
        self.assertLess(torso_scores["constant_body_twist_mean_displacement_error_m"], 1e-12)
        self.assertLess(torso_scores["constant_body_twist_final_displacement_error_m"], 1e-12)

    def test_path_headings_and_heading_scores(self):
        t = np.arange(1, 65) * .1
        np.testing.assert_allclose(g.path_headings(np.column_stack((t, 0 * t))), 0.)
        w = .3
        arc = np.column_stack((np.sin(w * t) / w, (1 - np.cos(w * t)) / w))
        np.testing.assert_allclose(g.path_headings(arc), w * (t - .05), atol=1e-9)
        stop = arc.copy()
        stop[30:] = stop[29]
        h = g.path_headings(stop)
        np.testing.assert_allclose(h[30:], w * (3. - .05), atol=1e-9)
        np.testing.assert_allclose(g.path_headings(np.zeros((64, 2))), 0.)
        scores = g.heading_scores(np.zeros(64), .1, .2 * t)
        self.assertAlmostEqual(scores["selected_final_displacement_error_m"], 1.28)
        self.assertAlmostEqual(scores["constant_body_twist_final_displacement_error_m"], .64)
        self.assertAlmostEqual(scores["selected_mean_displacement_error_m"], .2 * 3.25)
        self.assertAlmostEqual(scores["constant_body_twist_mean_displacement_error_m"], .1 * 3.25)


class ProvenanceTests(unittest.TestCase):
    def test_command_copies_and_integration_are_detected(self):
        vx, vy, wz = .25, .05, .2
        xy, yaw = twist_track(vx, vy, wz, seconds=10.)
        n = len(yaw)
        quat = np.column_stack((np.zeros(n), np.zeros(n), np.sin(yaw / 2), np.cos(yaw / 2))).astype(np.float32)
        pose = np.column_stack((xy, np.full(n, .75), quat)).astype(np.float32)
        command = np.column_stack((np.full(n, vx), np.full(n, vy), np.full(n, wz), np.full(n, .75))).astype(np.float32)
        gyro = np.column_stack((np.zeros((n, 5)), np.full(n, wz))).astype(np.float32)
        columns = dict(pose=pose, target=pose.copy(), imu=quat, gyro=gyro, command=command)
        audit = g.provenance(columns)
        self.assertEqual((audit["frames"], audit["position_equals_target"], audit["z_equals_commanded_height"],
                          audit["quaternion_equals_imu"]), (n, n, n, n))
        self.assertLess(audit["integrated_command_max_error_m"], .01)  # 30 Hz Euler on a 2.5 m arc
        self.assertAlmostEqual(audit["path_length_m"], math.hypot(vx, vy) * 10, places=2)
        columns["target"] = pose.copy()
        columns["target"][::2, 0] += .01
        self.assertEqual(g.provenance(columns)["position_equals_target"], n // 2)
        np.testing.assert_allclose(np.unwrap(g.yaw_of(quat)), yaw, atol=1e-6)


@unittest.skipUnless(shutil.which("ffmpeg"), "needs ffmpeg")
class DecodeTests(unittest.TestCase):
    def test_frame_numbers_map_to_the_frames_of_the_file(self):
        width, height, count = 32, 24, 90
        raw = b"".join(bytes([2 * k]) * (width * height * 3) for k in range(count))
        with tempfile.TemporaryDirectory() as scratch:
            video = Path(scratch) / "gray.mkv"
            subprocess.run(["ffmpeg", "-nostdin", "-loglevel", "error", "-f", "rawvideo", "-pix_fmt", "rgb24",
                            "-s", f"{width}x{height}", "-r", "30", "-i", "-", "-c:v", "ffv1", "-pix_fmt", "bgr0",
                            str(video)], input=raw, check=True, timeout=120)
            frames = [41, 45, 48, 52, 86, 41]
            out = g.decode(video, frames, width=width, height=height)
            self.assertEqual(out.shape, (6, height, width, 3))
            self.assertEqual([int(f.mean()) for f in out], [2 * k for k in frames])
            self.assertEqual([int(f.mean()) for f in g.decode(video, [0, 1, 2], width=width, height=height)], [0, 2, 4])
            with self.assertRaises(ValueError):
                g.decode(video, [80, 95], width=width, height=height)  # past the last frame


class ReportTests(unittest.TestCase):
    def test_resume_checks_the_selected_files_and_video_offset(self):
        episode = {"episode_index": 4, "length": 330, "data/chunk_index": 0, "data/file_index": 2,
                   f"videos/{g.VIDEO}/chunk_index": 0, f"videos/{g.VIDEO}/file_index": 1,
                   f"videos/{g.VIDEO}/from_timestamp": 2.}
        with tempfile.TemporaryDirectory() as scratch:
            root = Path(scratch)
            hashes = {}
            for path in (g.data_path(root, episode), g.video_path(root, episode)):
                path.parent.mkdir(parents=True)
                data = path.name.encode()
                path.write_bytes(data)
                hashes[str(path.relative_to(root))] = hashlib.sha256(data).hexdigest()
            windows = list(g.episode_windows(episode))
            self.assertEqual(windows[0]["video_frames"], [60 + f for f in g.cut_windows(330)[0]["frames"]])
            plan = {"dataset": {"episodes": [4], "file_sha256": hashes}, "selection": {"windows": windows}}
            g.verify_episodes(plan, root, {4: episode})
            shifted = {**episode, f"videos/{g.VIDEO}/from_timestamp": 3.}
            with self.assertRaisesRegex(ValueError, "frame selection"):
                g.verify_episodes(plan, root, {4: shifted})
            for key in hashes:
                with self.subTest(changed=key), self.assertRaisesRegex(ValueError, "dataset file"):
                    wrong = {"episodes": [4], "file_sha256": {**hashes, key: "0" * 64}}
                    g.verify_episodes({**plan, "dataset": wrong}, root, {4: episode})

    def test_resume_only_skips_distinct_scores_for_the_same_frames_and_weights(self):
        w = {"episode_index": 7, "anchor_s": 2., "video_frames": g.cut_windows(330)[0]["frames"]}
        plan = {"selection": {"windows": [w]}, "presentations": g.PRESENTATIONS}
        r = {**w, "record": "window", "plan_sha256": "pin", "checkpoint_sha256": "model", "presentation": "generic",
             "collision_risk": .3, "translation": {"collision_risk": .3}}
        self.assertEqual(g.scored_windows(plan, "pin", [r], "model"), {(7, 2., "generic")})
        for patch, message in [
            ({}, "duplicate score"),
            ({"video_frames": w["video_frames"][::-1]}, "wrong video"),
            ({"presentation": "other"}, "unknown presentation"),
            ({"checkpoint_sha256": "other"}, "checkpoint"),
            ({"plan_sha256": "other"}, "plan"),
            ({"episode_index": 8}, "unplanned"),
            ({"presentation": "pinhole-60deg", "collision_risk": .2}, "invalid risk"),
        ]:
            with self.subTest(change=patch), self.assertRaisesRegex(ValueError, message):
                g.scored_windows(plan, "pin", [r, {**r, **patch}], "model")

    def test_auc_and_quantiles(self):
        self.assertEqual(g.auc([.2, .8], [.5]), .5)
        self.assertEqual(g.auc([.6, .6], [.6, .1]), .75)
        for bad_real, bad_sim in [
            ([float("nan")], [.5]),
            ([.5], [float("nan")]),
            ([float("inf")], [.5]),
            ([True], [.5]),
            ([.5], [False]),
            ([], [.5]),
        ]:
            with self.subTest(real=bad_real, sim=bad_sim), self.assertRaises(ValueError):
                g.auc(bad_real, bad_sim)
        q = g.quantiles([0., 1., 2., 3., 4.])
        self.assertEqual((q["n"], q["q00"], q["q50"], q["q100"], q["mean"]), (5, 0., 2., 4., 2.))
        for bad_vals in [[], [float("nan")], [float("inf")], [True]]:
            with self.subTest(vals=bad_vals), self.assertRaises(ValueError):
                g.quantiles(bad_vals)
        w = {"episode_index": 7, "anchor_s": 2., "video_frames": g.cut_windows(330)[0]["frames"]}
        plan = {"selection": {"windows": [w]}, "presentations": g.PRESENTATIONS}
        for bad_risk in (True, False, float("nan"), float("inf"), -0.1, 1.1):
            bad_row = {
                **w, "record": "window", "plan_sha256": "pin", "checkpoint_sha256": "model",
                "presentation": "generic", "collision_risk": bad_risk,
                "translation": {"collision_risk": bad_risk},
            }
            with self.subTest(risk=bad_risk), self.assertRaisesRegex(ValueError, "invalid risk"):
                g.scored_windows(plan, "pin", [bad_row], "model")
        with tempfile.TemporaryDirectory() as scratch:
            path = Path(scratch) / "scores.jsonl"
            path.write_text('{"a": 1}\n\n{"a": 2}\n')
            self.assertEqual(g.read_rows(path), [{"a": 1}, {"a": 2}])
            path.write_text('{"a": 1}\n{"a": \n')
            with self.assertRaisesRegex(ValueError, "scores.jsonl:2"):
                g.read_rows(path)

    def test_plan_hash_and_report_grouping(self):
        frames = {w["anchor_s"]: w["frames"] for w in g.cut_windows(530)}
        windows = [{"episode_index": 0, "anchor_s": t, "video_frames": f} for t, f in frames.items()]
        plan = {
            "schema": g.SCHEMA, "status": "external-data evaluation",
            "dataset": {"repo": "r", "revision": "v", "episodes": [0]},
            "provenance": {"totals": {"frames": 530}, "max_integrated_command_error_m": .05,
                           "rule": "translation follows the command"},
            "primary_presentation": "generic", "presentations": g.PRESENTATIONS, "selection": {"windows": windows},
        }
        with tempfile.TemporaryDirectory() as scratch:
            path = Path(scratch) / "plan.json"
            path.write_text(json.dumps(plan))
            digest = hashlib.sha256(path.read_bytes()).hexdigest()
            self.assertEqual(g.load_plan(path, digest)["schema"], g.SCHEMA)
            with self.assertRaisesRegex(ValueError, "pre-registered"):
                g.load_plan(path, "0" * 64)

        def row(anchor, presentation, risk, heading_badas, heading_twist):
            score = dict(selected_mean_displacement_error_m=1., selected_final_displacement_error_m=2.,
                         constant_body_twist_mean_displacement_error_m=.5, constant_body_twist_final_displacement_error_m=1.,
                         speed_head_mps=4., sensor_speed_mps=.25, collision_risk=risk,
                         actual_endpoint_forward_left_m=[3., 4.], predicted_endpoint_forward_left_m=[.1, 0.])
            heading = dict(selected_mean_displacement_error_m=heading_badas, selected_final_displacement_error_m=heading_badas,
                           constant_body_twist_mean_displacement_error_m=heading_twist,
                           constant_body_twist_final_displacement_error_m=heading_twist)
            return {
                "record": "window", "plan_sha256": "d", "checkpoint_sha256": "m", "video_frames": frames.get(anchor),
                "presentation": presentation, "episode_index": 0, "anchor_s": anchor, "motion_stratum": "turning",
                "translation": score, "heading": heading, "torso_heading": heading, "collision_risk": risk,
                "measured_final_turn_rad": -.25, "predicted_final_heading_rad": .01,
            }

        rows = [row(2., "generic", .1, .3, .2), row(10.5, "generic", .7, .1, .2), row(2., "pinhole-60deg", .4, .5, .2)]
        sim = [{"record_sha256": str(i), "checkpoint_sha256": "m", "collision_risk": p} for i, p in enumerate((.5, .2))]
        out = g.report(plan, "d", rows, sim)
        self.assertFalse(out["coverage"]["real_complete"])
        self.assertEqual(out["coverage"]["missing_by_presentation"],
                         {"generic": 0, "pinhole-60deg": 1, "pinhole-70deg": 2})
        self.assertEqual(out["intrinsics"], plan["presentations"])
        self.assertEqual(out["provenance"]["rule"], plan["provenance"]["rule"])
        full = [dict(r, presentation=p) for p in g.PRESENTATIONS for r in rows[:2]]
        self.assertTrue(g.report(plan, "d", full, sim)["coverage"]["real_complete"])
        with self.assertRaisesRegex(ValueError, "duplicate score"):
            g.report(plan, "d", full[:-1] + [full[0]], sim)
        with self.assertRaisesRegex(ValueError, "duplicate simulated"):
            g.report(plan, "d", rows, sim + sim)
        with self.assertRaisesRegex(ValueError, "checkpoint"):
            g.report(plan, "d", rows, [dict(sim[0], checkpoint_sha256="x")])
        generic = out["presentations"]["generic"]
        self.assertEqual((generic["windows"], generic["strata"]), (2, {"turning": 2}))
        self.assertEqual((generic["a_heading_vs_imu_yaw"]["final"]["wins"], generic["a_heading_vs_imu_yaw"]["final"]["losses"]),
                         (1, 1))
        self.assertEqual(generic["b_translation_vs_command"]["final"]["losses"], 2)
        self.assertEqual(generic["c_risk"]["auc_real_above_sim"], .5)
        self.assertEqual(out["presentations"]["pinhole-60deg"]["windows"], 1)
        still = generic["exploratory_no_motion"]
        self.assertIn("not pre-registered", still["note"])
        # BADAS's 2 m final error against 5 m for standing still: 2 wins; headings .3 and .1 rad against .25 rad.
        self.assertEqual((still["translation_final_vs_no_motion"]["wins"], still["translation_final_vs_no_motion"]["losses"]), (2, 0))
        self.assertEqual((still["heading_final_vs_no_turn"]["wins"], still["heading_final_vs_no_turn"]["losses"]), (1, 1))
        self.assertAlmostEqual(still["badas_endpoint_m"]["q50"], .1)
        self.assertAlmostEqual(still["measured_final_turn_abs_rad"]["q50"], .25)
        self.assertNotIn("pinhole-70deg", out["presentations"])
        with self.assertRaises(ValueError):
            g.report(plan, "d", [row(19., "generic", .1, .1, .1)], [])
        with self.assertRaises(ValueError):
            g.report(plan, "other", rows, [])
        for bad_sim_risk in (True, False, float("nan"), float("inf"), -0.1, 1.1):
            with self.subTest(sim_risk=bad_sim_risk), self.assertRaisesRegex(ValueError, "invalid simulated risk"):
                g.report(plan, "d", rows, [{"record_sha256": "bad", "checkpoint_sha256": "m", "collision_risk": bad_sim_risk}])
