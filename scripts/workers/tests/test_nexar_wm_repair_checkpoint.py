"""Refit a readout on actual edited training forwards of a local checkpoint.

This synthetic model moves a recovered variable into a different feature after
erasure. A frozen natural probe misses it; a separately refitted edited probe
must recover it on held-out groups. Every forward uses the production worker
and real saved weights, without substituting loaders, clients or responses.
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
class CheckpointRepairTests(unittest.TestCase):
    def setUp(self):
        diagnostics_fixture.CheckpointDiagnosticsTests.setUp(self)
        config_path = self.checkpoint / "configuration_frob_checkpoint.py"
        config = config_path.read_text(encoding="utf-8")
        self.assertIn('"read": ["encoder", "tap"]', config)
        self.assertIn('"invocations": {"tap": 0}', config)
        config = config.replace(
            '"read": ["encoder", "tap"]', '"read": ["encoder", "tap", "reencoded"]',
        ).replace(
            '"invocations": {"tap": 0}', '"invocations": {"tap": 0, "reencoded": 0}',
        )
        config_path.write_text(config, encoding="utf-8")
        config_json_path = self.checkpoint / "config.json"
        config_json = json.loads(config_json_path.read_text(encoding="utf-8"))
        config_json["taps"]["read"].append("reencoded")
        config_json["taps"]["invocations"]["reencoded"] = 0
        config_json_path.write_text(json.dumps(config_json), encoding="utf-8")
        model_path = self.checkpoint / "modeling_frob_checkpoint.py"
        model = model_path.read_text(encoding="utf-8")
        self.assertIn("        self.tap = StructuredTap()", model)
        self.assertIn('        hidden = tapped.hidden_states[1]["latent"]', model)
        model = model.replace(
            "        self.tap = StructuredTap()",
            "        self.tap = StructuredTap()\n        self.reencoded = torch.nn.Identity()",
        ).replace(
            '        hidden = tapped.hidden_states[1]["latent"]',
            '        edited = tapped.hidden_states[1]["latent"]\n'
            "        erased = edited[..., 0] == 0\n"
            "        speed = frames[..., 0]\n"
            "        zero = torch.zeros_like(speed)\n"
            "        recoded = self.reencoded(torch.stack((\n"
            "            torch.where(erased, zero, speed),\n"
            "            torch.where(erased, speed, zero),\n"
            "        ), dim=-1))\n"
            "        hidden = torch.stack((recoded.sum(dim=-1), edited[..., 1]), dim=-1)",
        )
        # The added Identity has no parameters. Both natural and edited paths
        # therefore use exactly the encoder weights authored by the fixture.
        model_path.write_text(model, encoding="utf-8")

    def test_edited_training_refit_recovers_reencoded_signal_missed_by_frozen_probe(self):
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
        for tap in ("tap", "reencoded"):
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
        capture_dir, fit_dir = self.root / "capture-tap", self.root / "fit"
        fitting.prepare_factors(
            manifest=capture_dir / "fit-inputs.json", out_dir=fit_dir,
            mark="synthetic", ridge_alpha=0., random_controls=2, seed=5,
        )
        campaigns = {}
        for role, rows in (("train", captures["tap"]["rows"][:4]),
                           ("heldout", captures["tap"]["rows"][4:])):
            campaigns[role] = interventions.run_fitted_campaign(
                fit_bundle=fit_dir / "fit.json", model_dir=self.checkpoint,
                out_dir=self.root / ("campaign-" + role),
                cases=[{
                    "name": f"{role}-evaluation-{index}", "group_id": row["group_id"],
                    "frames_npy": capture_dir / row["frames"]["name"],
                } for index, row in enumerate(rows)],
                split_role=role, read_taps=["reencoded"], mark="synthetic", seed=17,
                alphas=(0., 1.), wall_time_s=180,
            )
            self.assertEqual(campaigns[role]["configuration"]["split_role"], role)
            for case in campaigns[role]["cases"]:
                self.assertEqual(case["baseline"]["model_mode"], "nexar-hf")
                self.assertEqual(case["baseline"]["initialization"], {"mode": "pretrained"})
        self.assertEqual({case["group_id"] for case in campaigns["train"]["cases"]}, set(train_groups))
        self.assertEqual({case["group_id"] for case in campaigns["heldout"]["cases"]}, set(heldout_groups))
        self.assertTrue(campaigns["train"]["fit_bundle"]["declared_training_membership_checked"])
        self.assertFalse(campaigns["train"]["fit_bundle"]["declared_heldout_membership_checked"])
        arguments = [
            "--capture", str(capture_dir / "capture.json"), "--fit-bundle", str(fit_dir / "fit.json"),
            "--campaign", str(self.root / "campaign-heldout" / "report.json"),
            "--out-dir", str(self.root / "analysis"), "--mark", "synthetic", "--alpha", "1",
            "--effect-floor", "1e-12", "--activation-atol", "1e-6", "--activation-rtol", "1e-6",
            "--readout-capture", str(self.root / "capture-reencoded" / "capture.json"),
            "--readout-ridge-alpha", "0", "--wall-time-s", "180",
            "--readout-training-campaign", str(self.root / "campaign-train" / "report.json"),
        ]
        stdout, stderr = io.StringIO(), io.StringIO()
        with contextlib.redirect_stdout(stdout), contextlib.redirect_stderr(stderr):
            status = analysis.main(arguments)
        self.assertEqual(status, 0, stderr.getvalue() + stdout.getvalue())
        self.assertEqual(json.loads(stdout.getvalue())["status"], "ok")
        report = json.loads((self.root / "analysis" / "analysis.json").read_text())
        self.assertEqual(len(report["readout_retention"]), 1)
        readout = report["readout_retention"][0]
        self.assertEqual(readout["tap"], "reencoded")
        self.assertTrue(readout["checks"]["edited_checkpoint_taps_verified"])
        self.assertFalse(readout["checks"]["downstream_order_attested"])
        self.assertEqual(readout["probe"]["split"]["train_rows"], 4)
        self.assertEqual(readout["probe"]["split"]["heldout_rows"], 12)
        np.testing.assert_allclose(readout["probe"]["fit"]["normalization"]["scale"], [2., 1.])
        self.assertAlmostEqual(readout["probe"]["baseline"]["targets"][0]["r2"], 1.)
        frozen = next(arm for arm in readout["probe"]["arms"] if arm["name"] == "primary")
        self.assertAlmostEqual(frozen["targets"][0]["r2"], 0.)
        self.assertAlmostEqual(frozen["targets"][0]["retention_ratio"], 0.)
        refitted = readout["probe"]["refitted"]
        self.assertTrue(refitted["edited_training_checkpoint_taps_verified"])
        self.assertEqual(len(refitted["arms"]), 3)
        primary = next(arm for arm in refitted["arms"] if arm["name"] == "primary")
        self.assertAlmostEqual(primary["targets"][0]["r2"], 1.)
        self.assertAlmostEqual(primary["targets"][0]["retention_ratio"], 1.)
        self.assertIsNone(primary["targets"][0]["retention_ratio_unavailable_reason"])
        self.assertFalse(any(report["authorization"].values()))
        self.assertIsNone(report["causal_use_verdict"])


if __name__ == "__main__":
    unittest.main()
