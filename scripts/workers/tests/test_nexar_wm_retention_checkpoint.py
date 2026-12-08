"""Measure readout recovery through a real local checkpoint and worker.

Two parameter-free modules expose a lost code and a code reconstructed from
an input bypass. This synthetic fixture tests production inference and probe
binding; it is not a released-checkpoint result or a causal-use verdict.
"""

import contextlib
import copy
import io
import json
import unittest

import test_nexar_wm_diagnostics_checkpoint as diagnostics_fixture


@unittest.skipIf(
    diagnostics_fixture.checkpoint_fixture.MISSING_DEPS,
    "optional dependencies unavailable: "
    + ", ".join(diagnostics_fixture.checkpoint_fixture.MISSING_DEPS),
)
class CheckpointRetentionTests(unittest.TestCase):
    def setUp(self):
        # Reuse the real encoder-weight authoring and offline environment. The
        # additional read modules below have no parameters, so the saved state
        # dictionary still exactly describes this model's trainable weights.
        diagnostics_fixture.CheckpointDiagnosticsTests.setUp(self)
        config_path = self.checkpoint / "configuration_frob_checkpoint.py"
        config = config_path.read_text(encoding="utf-8")
        self.assertIn('"read": ["encoder", "tap"]', config)
        self.assertIn('"invocations": {"tap": 0}', config)
        config = config.replace(
            '"read": ["encoder", "tap"]',
            '"read": ["encoder", "tap", "erased", "recovered"]',
        ).replace(
            '"invocations": {"tap": 0}',
            '"invocations": {"tap": 0, "erased": 0, "recovered": 0}',
        )
        config_path.write_text(config, encoding="utf-8")
        # Keep the serialized description consistent with the custom config
        # constructor used by AutoConfig during all three captures/campaign.
        config_json_path = self.checkpoint / "config.json"
        config_json = json.loads(config_json_path.read_text(encoding="utf-8"))
        config_json["taps"]["read"].extend(["erased", "recovered"])
        config_json["taps"]["invocations"].update(erased=0, recovered=0)
        config_json_path.write_text(json.dumps(config_json), encoding="utf-8")
        model_path = self.checkpoint / "modeling_frob_checkpoint.py"
        model = model_path.read_text(encoding="utf-8")
        self.assertIn("        self.tap = StructuredTap()", model)
        self.assertIn('        hidden = tapped.hidden_states[1]["latent"]', model)
        model = model.replace(
            "        self.tap = StructuredTap()",
            "        self.tap = StructuredTap()\n"
            "        self.erased = torch.nn.Identity()\n"
            "        self.recovered = torch.nn.Identity()",
        ).replace(
            '        hidden = tapped.hidden_states[1]["latent"]',
            '        hidden = self.erased(tapped.hidden_states[1]["latent"])\n'
            "        hidden = self.recovered(torch.stack((frames[..., 0], hidden[..., 1]), dim=-1))",
        )
        model_path.write_text(model, encoding="utf-8")

    def test_real_bypass_recovery_retains_readout_while_erased_branch_loses_it(self):
        import nexar_wm_analysis as analysis
        import nexar_wm_capture as capturing
        import nexar_wm_fit as fitting
        import nexar_wm_interventions as interventions

        np = self.np
        train = [(-2., -.25), (2., -.25), (-2., .25), (2., .25)]
        heldout = [(speed, nuisance) for speed in (-3., -2., -1., 1., 2., 3.)
                   for nuisance in (-1 / 64, 1 / 64)]
        train_groups = ["train-a", "train-b", "train-c", "train-d"]
        heldout_groups = [f"heldout-{index:02d}" for index in range(len(heldout))]
        manifest = {
            "schema": capturing.INPUT_SCHEMA, "tap": "tap",
            "tap_selection": {"output_path": ["hidden_states", 1, "latent"], "invocation": 0},
            "model_weight_id": capturing.hash_bytes((self.checkpoint / "model.safetensors").read_bytes()),
            "split": {"train": train_groups, "heldout": heldout_groups}, "cases": [],
        }
        for index, ((speed, nuisance), group) in enumerate(zip(
            train + heldout, train_groups + heldout_groups, strict=True,
        )):
            path = self.root / f"frames-{index}.npy"
            np.save(path, np.asarray([[speed, nuisance], [speed, nuisance]], dtype="<f4"), allow_pickle=False)
            manifest["cases"].append({
                "name": f"window-{index}", "group_id": group, "target": speed,
                "frames": {"path": path.name, "blake3": capturing.hash_bytes(path.read_bytes())},
            })
        captures = {}
        for tap in ("tap", "erased", "recovered"):
            source = copy.deepcopy(manifest)
            source["tap"] = tap
            if tap != "tap":
                source["tap_selection"] = {"invocation": 0}
            manifest_path = self.root / f"{tap}-inputs.json"
            manifest_path.write_text(json.dumps(source, allow_nan=False), encoding="utf-8")
            captures[tap] = capturing.capture_dataset(
                manifest=manifest_path, model_dir=self.checkpoint, out_dir=self.root / ("capture-" + tap),
                mark="synthetic", seed=17, wall_time_s=120,
            )
        capture_dir = self.root / "capture-tap"
        fit_dir, campaign_dir = self.root / "fit", self.root / "campaign"
        fitting.prepare_factors(
            manifest=capture_dir / "fit-inputs.json", out_dir=fit_dir,
            mark="synthetic", ridge_alpha=0., random_controls=2, seed=5,
        )
        campaign = interventions.run_fitted_campaign(
            fit_bundle=fit_dir / "fit.json", model_dir=self.checkpoint, out_dir=campaign_dir,
            cases=[{
                "name": f"evaluation-{index}", "group_id": row["group_id"],
                "frames_npy": capture_dir / row["frames"]["name"],
            } for index, row in enumerate(captures["tap"]["rows"][4:])],
            read_taps=["erased", "recovered"], mark="synthetic", seed=17,
            alphas=(0., 1.), wall_time_s=180,
        )
        for case in campaign["cases"]:
            self.assertEqual(case["baseline"]["model_mode"], "nexar-hf")
            self.assertEqual(case["baseline"]["initialization"], {"mode": "pretrained"})
        readout_paths = [self.root / ("capture-" + tap) / "capture.json" for tap in ("erased", "recovered")]
        arguments = [
            "--capture", str(capture_dir / "capture.json"), "--fit-bundle", str(fit_dir / "fit.json"),
            "--campaign", str(campaign_dir / "report.json"), "--out-dir", str(self.root / "analysis"),
            "--mark", "synthetic", "--alpha", "1", "--effect-floor", "1e-12",
            "--activation-atol", "1e-6", "--activation-rtol", "1e-6",
            "--readout-ridge-alpha", "0", "--wall-time-s", "180",
        ]
        for path in readout_paths:
            arguments.extend(["--readout-capture", str(path)])
        stdout, stderr = io.StringIO(), io.StringIO()
        with contextlib.redirect_stdout(stdout), contextlib.redirect_stderr(stderr):
            status = analysis.main(arguments)
        self.assertEqual(status, 0, stderr.getvalue() + stdout.getvalue())
        self.assertEqual(json.loads(stdout.getvalue())["status"], "ok")
        report = json.loads((self.root / "analysis" / "analysis.json").read_text())
        self.assertTrue(report["checks"]["edited_checkpoint_taps_verified"])
        readouts = {item["tap"]: item for item in report["readout_retention"]}
        self.assertEqual(set(readouts), {"erased", "recovered"})
        for tap, expected_retention in (("erased", 0.), ("recovered", 1.)):
            with self.subTest(tap=tap):
                readout = readouts[tap]
                self.assertEqual(readout["tap_selection"], {"invocation": 0})
                capture_path = self.root / ("capture-" + tap) / "capture.json"
                self.assertEqual(readout["capture"]["blake3"], capturing.hash_bytes(capture_path.read_bytes()))
                self.assertFalse(readout["checks"]["downstream_order_attested"])
                probe = readout["probe"]
                self.assertEqual(probe["schema"], "frob.wm.probe-retention/1")
                self.assertAlmostEqual(probe["baseline"]["targets"][0]["r2"], 1.)
                self.assertEqual(len(probe["arms"]), 3)
                primary = next(arm for arm in probe["arms"] if arm["name"] == "primary")
                target = primary["targets"][0]
                self.assertAlmostEqual(target["r2"], expected_retention)
                self.assertAlmostEqual(target["retention_ratio"], expected_retention)
                self.assertIsNone(target["retention_ratio_unavailable_reason"])
                if tap == "recovered":
                    for arm in probe["arms"]:
                        self.assertAlmostEqual(arm["targets"][0]["retention_ratio"], 1.)
        self.assertFalse(any(report["authorization"].values()))
        self.assertIsNone(report["causal_use_verdict"])


if __name__ == "__main__":
    unittest.main()
