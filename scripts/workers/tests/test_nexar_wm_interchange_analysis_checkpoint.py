"""Interchange effect analysis through actual saved checkpoint forwards.

This synthetic float32 model exposes nested tap outputs and nonlinear heads.
Every capture and intervention uses the production pretrained loader and worker;
the fixture makes no claim about a released model or calibrated physical slopes.
"""

import contextlib
import io
import json
import unittest

import test_nexar_wm_diagnostics_checkpoint as diagnostics_fixture


@unittest.skipIf(
    diagnostics_fixture.checkpoint_fixture.MISSING_DEPS,
    "optional dependencies unavailable: "
    + ", ".join(diagnostics_fixture.checkpoint_fixture.MISSING_DEPS),
)
class CheckpointInterchangeAnalysisTests(unittest.TestCase):
    def setUp(self):
        diagnostics_fixture.CheckpointDiagnosticsTests.setUp(self)

    def test_source_bound_interchange_reaches_actual_nonlinear_heads_and_analysis_cli(self):
        import nexar_wm_analysis as analysis
        import nexar_wm_capture as capturing
        import nexar_wm_fit as fitting
        import nexar_wm_interventions as interventions

        np = self.np
        train = [(-2., -.25), (2., -.25), (-2., .25), (2., .25)]
        bases = [(10. + index, index / 16.) for index in range(10)]
        sources = [(20. + index, -index / 16.) for index in range(10)]
        train_groups = ["train-a", "train-b", "train-c", "train-d"]
        heldout_groups = [f"base-{index:02d}" for index in range(10)]
        heldout_groups += [f"source-{index:02d}" for index in range(10)]
        manifest = {
            "schema": capturing.INPUT_SCHEMA, "tap": "tap",
            "tap_selection": {"output_path": ["hidden_states", 1, "latent"], "invocation": 0},
            "model_weight_id": capturing.hash_bytes((self.checkpoint / "model.safetensors").read_bytes()),
            "split": {"train": train_groups, "heldout": heldout_groups}, "cases": [],
        }
        for index, (value, group) in enumerate(zip(
            train + bases + sources, train_groups + heldout_groups, strict=True,
        )):
            path = self.root / f"frames-{index}.npy"
            np.save(path, np.asarray([value, value], dtype="<f4"), allow_pickle=False)
            manifest["cases"].append({
                "name": f"window-{index}", "group_id": group, "target": value[0],
                "frames": {"path": path.name, "blake3": capturing.hash_bytes(path.read_bytes())},
            })
        manifest_path = self.root / "capture-inputs.json"
        manifest_path.write_text(json.dumps(manifest, allow_nan=False), encoding="utf-8")
        capture_dir, fit_dir, campaign_dir = [self.root / name for name in ("capture", "fit", "campaign")]
        captured = capturing.capture_dataset(
            manifest=manifest_path, model_dir=self.checkpoint, out_dir=capture_dir,
            mark="synthetic", seed=17, wall_time_s=120,
        )
        fitting.prepare_factors(
            manifest=capture_dir / "fit-inputs.json", out_dir=fit_dir, method="interchange",
            mark="synthetic", ridge_alpha=0., random_controls=2, seed=5,
        )
        cases = []
        for index in range(10):
            base, source = captured["rows"][4 + index], captured["rows"][14 + index]
            cases.append({
                "name": f"interchange-{index}", "group_id": base["group_id"],
                "frames_npy": capture_dir / base["frames"]["name"],
                "source_group_id": source["group_id"],
                "source_frames_npy": capture_dir / source["frames"]["name"],
            })
        campaign = interventions.run_fitted_campaign(
            fit_bundle=fit_dir / "fit.json", model_dir=self.checkpoint, out_dir=campaign_dir,
            cases=cases, mark="synthetic", seed=17, alphas=(0., .5, 1.), wall_time_s=180,
        )
        for index, case in enumerate(campaign["cases"]):
            for response in (case["baseline"], case["source"]):
                self.assertEqual(response["model_mode"], "nexar-hf")
                self.assertEqual(response["initialization"], {"mode": "pretrained"})
            selected = next(item for item in case["observations"] if item["alpha"] == .5)
            path = np.load(campaign_dir / selected["heads"]["ego_path"]["edited"]["name"], allow_pickle=False)
            speed = 15. + index
            np.testing.assert_array_equal(path, [[speed, speed ** 2], [2 * speed, speed ** 3]])
        arguments = [
            "--capture", str(capture_dir / "capture.json"), "--fit-bundle", str(fit_dir / "fit.json"),
            "--campaign", str(campaign_dir / "report.json"), "--out-dir", str(self.root / "analysis"),
            "--mark", "synthetic", "--alpha", "0.5", "--effect-floor", "1e-12",
            "--activation-atol", "1e-6", "--activation-rtol", "1e-6", "--wall-time-s", "180",
        ]
        stdout, stderr = io.StringIO(), io.StringIO()
        with contextlib.redirect_stdout(stdout), contextlib.redirect_stderr(stderr):
            status = analysis.main(arguments)
        self.assertEqual(status, 0, stderr.getvalue() + stdout.getvalue())
        self.assertEqual(json.loads(stdout.getvalue())["status"], "ok")
        report = json.loads((self.root / "analysis" / "analysis.json").read_text(encoding="utf-8"))
        self.assertEqual(report["method"], "interchange")
        self.assertEqual(report["interchange_pairing"]["component_count"], 10)
        self.assertEqual([case["source_capture_row"] for case in report["cases"]], list(range(14, 24)))
        self.assertTrue(report["checks"]["source_anchor_activations_verified"])
        self.assertTrue(report["checks"]["heldout_source_predictions_match"])
        self.assertEqual(report["heads"]["ego_speed"]["normalization"]["variance"], 4.)
        self.assertEqual(report["heads"]["ego_path"]["normalization"]["variance"], 84.)
        for head in report["heads"].values():
            self.assertEqual(head["comparison"]["bounds"]["n"], 10)
        np.testing.assert_allclose(report["heads"]["ego_speed"]["comparison"]["effects"]["primary"], [6.25] * 10)
        expected = [(125. + ((speed + 5.) ** 2 - speed ** 2) ** 2
                     + ((speed + 5.) ** 3 - speed ** 3) ** 2) / 84. for speed in range(10, 20)]
        np.testing.assert_allclose(report["heads"]["ego_path"]["comparison"]["effects"]["primary"], expected)
        doses = report["interchange_doses"]
        self.assertFalse(doses["calibration_available"])
        np.testing.assert_allclose(np.asarray(doses["edited_readouts"])[:, 0], np.arange(15., 25.)[:, None])
        np.testing.assert_allclose(doses["primary_interpolation_residuals"], 0., atol=1e-12)
        self.assertEqual(doses["training_label_ranges"]["minimum"], [-2.])
        self.assertEqual(doses["training_label_ranges"]["maximum"], [2.])
        self.assertIsNone(doses["lawful_slope"])
        self.assertIsNone(report["causal_use_verdict"])
        self.assertFalse(any(report["authorization"].values()))


if __name__ == "__main__":
    unittest.main()
