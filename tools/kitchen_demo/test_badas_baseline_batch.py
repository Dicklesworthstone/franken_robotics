import hashlib
import json
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path
from urllib.parse import parse_qs, urlsplit

from tools.kitchen_demo import badas_baseline_batch as batch

CHECKPOINT = "ef0e12517cbea460e644e8aa6153f52923306b1cc7651fc74ed5551688c011c7"


def plan(**overrides):
    args = dict(robots=["optimus", "g1"], arms=[("observe", 3), ("apply", 1)], future_frames=52,
                checkpoint=CHECKPOINT, site_commit="a41fabf5")
    return batch.make_plan(**{**args, **overrides})


def scored(robot, tick, badas_final, twist_final, stratum="straight", checkpoint=CHECKPOINT):
    return dict(robot_id=robot, generation=1, exposure_tick=tick, capture_time_s=tick / 32, native_time_s=tick / 30,
                motion_stratum=stratum, sensor_speed_mps=.25, selected_mean_displacement_error_m=badas_final / 2,
                constant_body_twist_mean_displacement_error_m=twist_final / 2,
                selected_final_displacement_error_m=badas_final, constant_body_twist_final_displacement_error_m=twist_final,
                future_path_length_m=1., future_body_lateral_travel_m=.1, future_max_abs_turn_rad=.1,
                record_sha256="ab" * 32, checkpoint_sha256=checkpoint)


class PlanTests(unittest.TestCase):
    def test_plan_fixes_selection_strata_and_arms(self):
        p = plan()
        self.assertEqual(p, plan())
        self.assertEqual(p["selection"]["stride_frames"], 68)
        self.assertEqual(p["selection"]["stride_s"], 8.5)
        self.assertEqual([r["robot_id"] for r in p["selection"]["robots"]], ["optimus-01", "g1-01"])
        observe, apply = p["selection"]["arms"]
        self.assertTrue(observe["primary"] and not apply["primary"])
        self.assertEqual(observe["query"]["cameraPolicy"], "observe")
        self.assertNotIn("cameraPolicy", apply["query"])
        self.assertEqual(p["strata"], batch.eye.STRATA)
        self.assertEqual(p["reality"], "no-claim")
        for bad in (dict(robots=["hexapod"]), dict(robots=["g1", "g1"]), dict(arms=[("observe", 3), ("observe", 2)]),
                    dict(arms=[("random", 3)]), dict(arms=[("observe", 0)]), dict(future_frames=129),
                    dict(checkpoint="abc")):
            with self.subTest(bad=bad), self.assertRaises(ValueError):
                plan(**bad)

    def test_plan_hash_is_checked_before_use(self):
        with tempfile.TemporaryDirectory() as scratch:
            path = Path(scratch) / "plan.json"
            path.write_text(json.dumps(plan()))
            digest = batch.sha256(path)
            self.assertEqual(batch.load_plan(path, digest)["schema"], batch.SCHEMA)
            path.write_text(json.dumps(plan(future_frames=40)))
            with self.assertRaisesRegex(ValueError, "pre-registered"):
                batch.load_plan(path, digest)

    def test_capture_command_carries_the_planned_arm_and_robot(self):
        p = plan()
        robot = p["selection"]["robots"][1]
        command = batch.capture_command(p, "observe", robot, "http://127.0.0.1:18911/kitchen/", Path("o.jsonl"), 900)
        self.assertEqual(command[command.index("--robot-id") + 1], "g1-01")
        self.assertEqual(command[command.index("--clips") + 1], "3")
        self.assertEqual(command[command.index("--future-frames") + 1], "52")
        self.assertIn("--world-safety", command)
        query = parse_qs(urlsplit(command[command.index("--url") + 1]).query)
        self.assertEqual({k: v[0] for k, v in query.items()},
                         {"scenario": "patrol", "renderer": "webgl", "evaluation": "lockstep", "cameras": "selected",
                          "physics": "world", "worldThread": "page", "cameraPolicy": "observe", "robot": "g1"})
        apply = batch.capture_command(p, "apply", robot, "http://h/kitchen/", Path("a.jsonl"), 900)
        self.assertEqual(apply[apply.index("--clips") + 1], "1")
        self.assertNotIn("cameraPolicy", apply[apply.index("--url") + 1])
        pinned = batch.capture_command(p, "apply", robot, "http://h/kitchen/", Path("a.jsonl"), 900,
                                       Path("/export/tools/kitchen_demo/capture_eye_trajectory.mjs"))
        self.assertEqual(pinned[:2], ["node", "/export/tools/kitchen_demo/capture_eye_trajectory.mjs"])
        self.assertEqual(pinned[2:], apply[2:])
        with self.assertRaises(ValueError):
            batch.capture_command(p, "observe", robot, "file:///kitchen/", Path("x"), 9)
        with self.assertRaises(ValueError):
            batch.capture_command(p, "shadow", robot, "http://h/kitchen/", Path("x"), 9)


class ScoreAndReportTests(unittest.TestCase):
    def test_chunks_keep_record_bytes_and_respect_the_scorer_limit(self):
        with tempfile.TemporaryDirectory() as scratch:
            capture = Path(scratch) / "observe.g1-01.capture.jsonl"
            lines = [json.dumps({"i": i}).encode() + b"\n" for i in range(batch.CHUNK + 3)]
            capture.write_bytes(b"".join(lines))
            paths = batch.chunks(capture, scratch, "observe.g1-01")
            self.assertEqual([p.name for p in paths], ["observe.g1-01.chunk000.jsonl", "observe.g1-01.chunk001.jsonl"])
            self.assertEqual(paths[0].read_bytes(), b"".join(lines[:batch.CHUNK]))
            self.assertEqual(paths[1].read_bytes(), b"".join(lines[batch.CHUNK:]))
            self.assertEqual(batch.chunks(capture, scratch, "observe.g1-01"), paths)
            paths[1].write_bytes(b"{}\n")
            with self.assertRaisesRegex(ValueError, "differs"):
                batch.chunks(capture, scratch, "observe.g1-01")

    def test_verdict_follows_the_preregistered_falsifier(self):
        self.assertTrue(batch.verdict(dict(badas_win_rate=.7, badas_win_rate_ci95=[.6, .8])).startswith("falsified"))
        self.assertTrue(batch.verdict(dict(badas_win_rate=.2, badas_win_rate_ci95=[.1, .3])).startswith("constant twist"))
        self.assertTrue(batch.verdict(dict(badas_win_rate=.55, badas_win_rate_ci95=[.45, .65])).startswith("inconclusive"))
        self.assertTrue(batch.verdict(dict(badas_win_rate=None, badas_win_rate_ci95=[0., 1.])).startswith("inconclusive"))

    def test_report_states_n_strata_win_rate_interval_and_plan_hash(self):
        p = plan()
        rows = [scored("optimus-01", 64, 1.1, .7), scored("optimus-01", 336, .4, .6, "turning"),
                scored("g1-01", 64, 1.0, .5, "lateral"), scored("g1-01", 336, .9, .8, "turning")]
        report = batch.build_report(p, "f" * 64, "observe", rows)
        self.assertEqual((report["windows"], report["planned_windows"], report["plan_sha256"]), (4, 6, "f" * 64))
        self.assertEqual(report["strata"], {"lateral": 1, "straight": 1, "turning": 2})
        final = report["pooled"]["final"]
        self.assertEqual((final["wins"], final["losses"]), (1, 3))
        self.assertEqual(final["badas_win_rate_ci95"], batch.eye.clopper_pearson(1, 4))
        self.assertEqual(final["sign_test_p_two_sided"], batch.eye.sign_test(1, 3))
        self.assertAlmostEqual(report["pooled"]["strata"]["turning"]["final"]["median_badas_error_m"], .65)
        self.assertEqual(sorted(report["per_robot"]), ["g1-01", "optimus-01"])
        self.assertTrue(report["verdict"].startswith("inconclusive"))
        log = batch.window_log(rows[1], "observe", "f" * 64)
        self.assertEqual(log["window_id"], "optimus-01/g1/t336")
        self.assertEqual(log["badas_vs_constant_twist_final"], "win")
        self.assertAlmostEqual(log["first_input_capture_time_s"], 336 / 32 - 15 / 8)
        for bad in ([scored("optimus-01", 64, 1., 1., checkpoint="0" * 64)], [scored("quad-arm-01", 64, 1., 1.)],
                    [scored("g1-01", 64, 1., 1.), scored("g1-01", 64, 1., 2.)], []):
            with self.subTest(bad=bad), self.assertRaises(ValueError):
                batch.build_report(p, "f" * 64, "observe", bad)


class SeededFamilyTests(unittest.TestCase):
    def test_seeded_plan_cells_and_commands(self):
        p = plan(seeds=[3, 5], arms=[("observe", 4)])
        self.assertEqual(p["selection"]["seeds"], [3, 5])
        self.assertIn("never resampled", p["selection"]["seed_family"])
        stems = [stem for *_, stem in batch.cells(p)]
        self.assertEqual(stems, ["observe.optimus-01.s3", "observe.optimus-01.s5", "observe.g1-01.s3", "observe.g1-01.s5"])
        self.assertEqual([stem for *_, stem in batch.cells(plan())],
                         ["observe.optimus-01", "observe.g1-01", "apply.optimus-01", "apply.g1-01"])
        name, robot, seed, _ = batch.cells(p)[1]
        command = batch.capture_command(p, name, robot, "http://h/kitchen/", Path("o.jsonl"), 900, seed=seed)
        self.assertEqual(command[-2:], ["--seed", "5"])
        self.assertNotIn("--seed", batch.capture_command(plan(), "observe", robot, "http://h/kitchen/", Path("o"), 9))
        for bad in ([], [1, 1], [-1], [2**32], [1.5]):
            with self.subTest(seeds=bad), self.assertRaises(ValueError):
                plan(seeds=bad)

    def test_seeded_report_keys_windows_by_seed_and_lists_exclusions(self):
        p = plan(seeds=[3, 5], arms=[("observe", 2)])
        rows = [dict(scored("optimus-01", 64, 1.1, .7), patrol_seed=3, patrol_family_sha256="a" * 64),
                dict(scored("optimus-01", 64, .5, .7), patrol_seed=5, patrol_family_sha256="a" * 64)]
        excluded = [dict(arm="observe", robot_id="g1-01", seed=3, stem="observe.g1-01.s3", reason="Excluded patrol seed 3")]
        other_plan = dict(arm="observe", robot_id="g1-01", seed=4, stem="observe.g1-01.s4", reason="Excluded patrol seed 4")
        report = batch.build_report(p, "f" * 64, "observe", rows, excluded + [other_plan])
        self.assertEqual((report["windows"], report["planned_kitchens"], report["planned_windows"]), (2, 4, 8))
        self.assertEqual(report["excluded_kitchens"], excluded)
        self.assertEqual(report["patrol_family_sha256"], "a" * 64)
        self.assertEqual(batch.window_id(rows[1]), "optimus-01/s5/g1/t64")
        self.assertEqual(batch.window_log(rows[1], "observe", "f" * 64)["patrol_seed"], 5)
        for bad in ([rows[0], dict(rows[0])], [dict(rows[0], patrol_seed=4)],
                    [rows[0], dict(rows[1], patrol_family_sha256="b" * 64)]):
            with self.subTest(bad=bad), self.assertRaises(ValueError):
                batch.build_report(p, "f" * 64, "observe", bad)

    def test_exclusion_log_reader(self):
        with tempfile.TemporaryDirectory() as scratch:
            path = Path(scratch) / "exclusions.jsonl"
            self.assertEqual(batch.read_jsonl(path), [])
            path.write_text('{"stem": "a"}\n\n{"stem": "b"}\n')
            self.assertEqual([r["stem"] for r in batch.read_jsonl(path)], ["a", "b"])
            path.write_text('{"stem": \n')
            with self.assertRaisesRegex(ValueError, "exclusions.jsonl:1"):
                batch.read_jsonl(path)

    def test_report_cli_scopes_score_chunks_to_planned_cells_in_shared_dir(self):
        with tempfile.TemporaryDirectory() as scratch:
            root = Path(scratch)
            plan_doc = plan(
                robots=["optimus"],
                arms=[("observe", 1)],
                seeds=[1],
            )
            plan_path = root / "plan.json"
            plan_bytes = json.dumps(plan_doc).encode("utf-8")
            plan_path.write_bytes(plan_bytes)
            plan_sha = hashlib.sha256(plan_bytes).hexdigest()

            def score_row(robot: str, seed: int) -> str:
                row = dict(scored(robot, 32, 0.4, 0.9), patrol_seed=seed, patrol_family_sha256="a" * 64)
                return json.dumps(row)

            # Planned chunk for plan.json (optimus-01, seed 1)
            (root / "observe.optimus-01.s1.chunk000.scores.jsonl").write_text(
                score_row("optimus-01", 1) + "\n", encoding="utf-8"
            )
            # Unplanned sibling chunks sharing the same --dir (extra seed 2 + extra robot g1-01)
            (root / "observe.optimus-01.s2.chunk000.scores.jsonl").write_text(
                score_row("optimus-01", 2) + "\n", encoding="utf-8"
            )
            (root / "observe.g1-01.s1.chunk000.scores.jsonl").write_text(
                score_row("g1-01", 1) + "\n", encoding="utf-8"
            )

            proc = subprocess.run(
                [sys.executable, str(Path(batch.__file__)), "report",
                 "--plan", str(plan_path), "--plan-sha256", plan_sha, "--dir", str(root)],
                capture_output=True, text=True, timeout=60, check=False,
            )
            self.assertEqual(proc.returncode, 0, proc.stdout + proc.stderr)
            report_doc = json.loads((root / "report.json").read_text(encoding="utf-8"))
            self.assertEqual(report_doc["arms"]["observe"]["windows"], 1)
            self.assertEqual(report_doc["arms"]["observe"]["planned_kitchens"], 1)

    def test_build_report_filters_unplanned_robot_exclusions_and_cli_rejects_malformed_args(self):
        p = plan(robots=["optimus"], seeds=[3], arms=[("observe", 1)])
        rows = [dict(scored("optimus-01", 64, 1.1, .7), patrol_seed=3, patrol_family_sha256="a" * 64)]
        unplanned_robot = [dict(arm="observe", robot_id="g1-01", seed=3, stem="observe.g1-01.s3", reason="other plan")]
        report = batch.build_report(p, "f" * 64, "observe", rows, unplanned_robot)
        self.assertEqual(report["excluded_kitchens"], [])

        with tempfile.TemporaryDirectory() as scratch:
            out = Path(scratch) / "bad-plan.json"
            for flag, value in (("--seeds", "1,5-2"), ("--seeds", "1-"), ("--seeds", ""),
                                ("--arms", "observe"), ("--arms", "observe:10:99")):
                with self.subTest(flag=flag, value=value):
                    proc = subprocess.run(
                        [sys.executable, str(Path(batch.__file__)), "plan", "--out", str(out),
                         "--checkpoint-sha256", "a" * 64, "--kitchen-build-commit", "b" * 40, flag, value],
                        capture_output=True, text=True, timeout=30, check=False,
                    )
                    self.assertNotEqual(proc.returncode, 0)
                    self.assertIn("badas_baseline_batch:", proc.stderr)
                    self.assertFalse(out.exists())

    def test_capture_uses_atomic_partial_and_refuses_truncated_existing_capture(self):
        with tempfile.TemporaryDirectory() as scratch:
            root = Path(scratch)
            plan_doc = plan(robots=["optimus"], arms=[("observe", 2)], seeds=[1])
            plan_path = root / "plan.json"
            plan_bytes = json.dumps(plan_doc).encode("utf-8")
            plan_path.write_bytes(plan_bytes)
            plan_sha = hashlib.sha256(plan_bytes).hexdigest()

            stub = root / "stub_capture.mjs"
            marker = root / "attempt.txt"
            stub.write_text(
                "import { readFileSync, writeFileSync } from 'node:fs';\n"
                "const args = process.argv.slice(2);\n"
                "const out = args[args.indexOf('--out') + 1];\n"
                f"const attempt = Number(readFileSync({json.dumps(str(marker))}, 'utf8').trim());\n"
                "if (attempt === 1) {\n"
                "  writeFileSync(out, JSON.stringify({clip: 1}) + '\\n');\n"
                "  process.stderr.write('simulated mid-capture timeout\\n');\n"
                "  process.exit(1);\n"
                "}\n"
                "writeFileSync(out, JSON.stringify({clip: 1}) + '\\n' + JSON.stringify({clip: 2}) + '\\n');\n",
                encoding="utf-8",
            )
            marker.write_text("1", encoding="utf-8")
            cmd = [
                sys.executable, str(Path(batch.__file__)), "capture",
                "--plan", str(plan_path), "--plan-sha256", plan_sha,
                "--url", "http://127.0.0.1:18911/kitchen/", "--dir", str(root),
                "--capture-script", str(stub), "--timeout-s", "30",
            ]
            # Attempt 1 fails mid-capture: must NOT promote partial file to final .capture.jsonl.
            first = subprocess.run(cmd, capture_output=True, text=True, timeout=30, check=False)
            self.assertNotEqual(first.returncode, 0)
            self.assertIn("simulated mid-capture timeout", first.stderr)
            final_capture = root / "observe.optimus-01.s1.capture.jsonl"
            self.assertFalse(final_capture.exists())
            self.assertTrue((root / "observe.optimus-01.s1.capture.partial.0.jsonl").exists())

            # Attempt 2 succeeds: must not skip, writes all 2 windows via new partial, and promotes atomically.
            marker.write_text("2", encoding="utf-8")
            second = subprocess.run(cmd, capture_output=True, text=True, timeout=30, check=False)
            self.assertEqual(second.returncode, 0, second.stdout + second.stderr)
            self.assertTrue(final_capture.exists())
            self.assertEqual(len(batch.read_jsonl(final_capture)), 2)

            # Attempt 3 skips cleanly when final capture has all planned windows.
            third = subprocess.run(cmd, capture_output=True, text=True, timeout=30, check=False)
            self.assertEqual(third.returncode, 0, third.stdout + third.stderr)
            self.assertIn("already captured or excluded", third.stdout)

            # A pre-existing truncated final capture must be refused instead of silently skipped.
            final_capture.write_text('{"clip": 1}\n', encoding="utf-8")
            fourth = subprocess.run(cmd, capture_output=True, text=True, timeout=30, check=False)
            self.assertNotEqual(fourth.returncode, 0)
            self.assertIn("incomplete capture cannot be skipped", fourth.stderr)
