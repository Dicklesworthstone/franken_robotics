#!/usr/bin/env python3
"""Unit tests for `scripts/lib/planted_catalog.py` (`RC2-43`).

Verifies:
1. All 12 converted workspace crates' `src/planted.rs` catalogs load cleanly,
   including aliases (`frob-lie`) and compile-time Cargo feature exceptions
   (`frob-core/nc-torque-alias-first-moment`).
2. Strict two-way enforcement on mutation controls:
   - Missing plant marked `runnable` -> FAILS (`actual='runnable'`, `expected='obligation'`).
   - Present plant left as `obligation` -> FAILS (`actual='obligation'`, `expected='runnable'`).
   - Catalogue-obligated row (`catalogue_obligation=True`) -> expects `obligation` even
     if a planted switch exists.
3. Non-mutation fixture check matches `seeder.rs::control_is_plantable_in_workspace`.
4. Live `crates/frob-conformance/registry/controls.toml` has ZERO unplantable `runnable`
   controls and ZERO plantable non-catalogue-obligated `mutation` controls left as `obligation`.
5. `for_roots` prefers scratch `crates/` when staged and falls back to repo root otherwise.

Run: python3 -B scripts/lib/tests/test_planted_catalog.py
"""

from __future__ import annotations

import pathlib
import sys
import tempfile
import tomllib
import unittest

LIB_DIR = pathlib.Path(__file__).resolve().parents[1]
REPO_ROOT = pathlib.Path(__file__).resolve().parents[3]
if str(LIB_DIR) not in sys.path:
    sys.path.insert(0, str(LIB_DIR))

import planted_catalog as pc  # noqa: E402


class TestPlantedCatalog(unittest.TestCase):
    @classmethod
    def setUpClass(cls) -> None:
        cls.index = pc.PlantedCatalogIndex.load(REPO_ROOT)

    def test_loads_all_converted_workspace_catalogs(self) -> None:
        expected_crates = {
            "frob-actuate",
            "frob-algebra",
            "frob-arena",
            "frob-cert",
            "frob-conformance",
            "frob-core",
            "frob-design",
            "frob-kir",
            "frob-lie",
            "frob-scene",
            "frob-verbs",
            "frob-worldmodel",
        }
        self.assertTrue(
            expected_crates.issubset(self.index.catalogs.keys()),
            f"missing catalogs: {expected_crates - set(self.index.catalogs.keys())}",
        )
        lie_cat = self.index.catalogs["frob-lie"]
        self.assertGreaterEqual(len(lie_cat.ids), 28)
        self.assertGreaterEqual(len(lie_cat.aliases), 4)
        self.assertTrue(lie_cat.contains("nc-0464"))
        self.assertTrue(lie_cat.contains("cx-100"))

    def test_compile_time_feature_exception_recognized(self) -> None:
        ctrl = {
            "id": "NC-0012",
            "seed": "CX-354",
            "kind": "mutation",
            "target": "frob-core::proof_objects::first_moment",
            "feature": "frob-core/nc-torque-alias-first-moment",
            "state": "runnable",
        }
        ok, actual, expected = self.index.check_control_state(ctrl)
        self.assertTrue(ok)
        self.assertEqual((actual, expected), ("runnable", "runnable"))

    def test_both_directions_enforced_for_mutations(self) -> None:
        # Direction 1: missing plant marked runnable MUST fail.
        missing_but_runnable = {
            "id": "NC-2816",
            "seed": "CX-167",
            "kind": "mutation",
            "target": "N18a-03:cx-167",
            "feature": "cx-167",
            "state": "runnable",
        }
        ok, actual, expected = self.index.check_control_state(missing_but_runnable)
        self.assertFalse(ok)
        self.assertEqual((actual, expected), ("runnable", "obligation"))

        # Same missing plant marked obligation MUST pass.
        missing_and_obligation = dict(missing_but_runnable, state="obligation")
        ok2, actual2, expected2 = self.index.check_control_state(missing_and_obligation)
        self.assertTrue(ok2)
        self.assertEqual((actual2, expected2), ("obligation", "obligation"))

        # Direction 2: present plant left as obligation MUST fail (forgotten promotion).
        present_but_obligation = {
            "id": "NC-0464",
            "seed": "KA-039",
            "kind": "mutation",
            "target": "frob-lie::tests::laws_c01::s2_closure_and_class",
            "feature": "nc-0464",
            "state": "obligation",
        }
        ok3, actual3, expected3 = self.index.check_control_state(present_but_obligation)
        self.assertFalse(ok3)
        self.assertEqual((actual3, expected3), ("obligation", "runnable"))

        # Same present plant marked runnable (or omitted default) MUST pass.
        present_and_runnable = dict(present_but_obligation)
        present_and_runnable.pop("state")
        ok4, actual4, expected4 = self.index.check_control_state(present_and_runnable)
        self.assertTrue(ok4)
        self.assertEqual((actual4, expected4), ("runnable", "runnable"))

        # Catalogue-level obligation (word-only / un-rerun FACT) stays obligation even if planted.
        ok5, actual5, expected5 = self.index.check_control_state(
            present_but_obligation, catalogue_obligation=True
        )
        self.assertTrue(ok5)
        self.assertEqual((actual5, expected5), ("obligation", "obligation"))

    def test_prose_and_special_targets_resolve(self) -> None:
        for ctrl, want in [
            (
                {"seed": "CX-037", "target": "SPEC-C-12:cx-037", "feature": "cx-037"},
                ("frob-design", "cx-037"),
            ),
            (
                {
                    "seed": "CX-200",
                    "target": "frob-sensorium clock contract (BD-078) drift",
                    "feature": "sched-every-13th",
                },
                ("frob-sense", "sched-every-13th"),
            ),
            (
                {
                    "seed": "CX-368",
                    "target": "the observation normalizer",
                    "feature": "normalizer-in-segment",
                },
                ("frob-conformance", "normalizer-in-segment"),
            ),
            (
                {
                    "seed": "CX-371",
                    "target": "the stream keying of frob-core",
                    "feature": "sequential-stream",
                },
                ("frob-core", "sequential-stream"),
            ),
            (
                {
                    "seed": "CX-372",
                    "target": "the diagonal scaling K-scale",
                    "feature": "chol-scale-by-ten",
                },
                ("frob-conformance", "chol-scale-by-ten"),
            ),
            (
                {
                    "seed": "KA-613",
                    "target": "N24b-01:eval-preanalyze-power",
                    "feature": "nc-0399",
                },
                ("frob-conformance", "nc-0399"),
            ),
            (
                {
                    "seed": "KA-067",
                    "target": "SPEC-C-09:ka-067",
                    "feature": "frob-conformance/ka-067",
                },
                ("frob-conformance", "ka-067"),
            ),
        ]:
            self.assertEqual(pc.resolve_mutation_crate_and_feature(ctrl), want)

    def test_live_controls_toml_matches_catalogs(self) -> None:
        ctrls = tomllib.loads(
            (REPO_ROOT / "crates/frob-conformance/registry/controls.toml").read_text(
                encoding="utf-8"
            )
        )["control"]
        # Every runnable control in controls.toml MUST be plantable in the workspace.
        unplantable_runnable = []
        # Every plantable CX-/KA- mutation control MUST be runnable (no forgotten promotion).
        forgotten_promotions = []
        for c in ctrls:
            state = c.get("state", "runnable")
            if c["kind"] == "mutation":
                is_seeded_family = c["seed"].startswith(("CX-", "KA-"))
                ok, actual, expected = self.index.check_control_state(
                    c, catalogue_obligation=False
                )
                if not ok:
                    if actual == "runnable":
                        unplantable_runnable.append((c["id"], c["seed"], c.get("feature")))
                    elif is_seeded_family:
                        forgotten_promotions.append((c["id"], c["seed"], c.get("feature")))
            else:
                if state == "runnable" and not self.index.is_non_mutation_plantable(c):
                    unplantable_runnable.append((c["id"], c["seed"], c.get("fixture")))

        self.assertEqual(unplantable_runnable, [], f"unplantable runnable: {unplantable_runnable}")
        self.assertEqual(forgotten_promotions, [], f"forgotten promotions: {forgotten_promotions}")

    def test_for_roots_prefers_scratch_catalogs_and_falls_back(self) -> None:
        with tempfile.TemporaryDirectory() as td:
            scratch = pathlib.Path(td)
            # Empty scratch falls back to REPO_ROOT catalogs.
            idx_fb = pc.PlantedCatalogIndex.for_roots(scratch, REPO_ROOT)
            self.assertIn("frob-lie", idx_fb.catalogs)

            # Scratch with its own planted.rs overrides repo root completely.
            planted_dir = scratch / "crates" / "frob-synth" / "src"
            planted_dir.mkdir(parents=True)
            (scratch / "crates" / "frob-synth" / "Cargo.toml").write_text(
                '[package]\nname = "frob-synth"\n[features]\nplanted = []\n',
                encoding="utf-8",
            )
            (planted_dir / "planted.rs").write_text(
                'pub const CATALOG: PlantedCatalog = PlantedCatalog {\n'
                '    crate_name: "frob-synth",\n'
                '    ids: &["synth-bug"],\n'
                '    aliases: &[],\n'
                '};\n',
                encoding="utf-8",
            )
            idx_local = pc.PlantedCatalogIndex.for_roots(scratch, REPO_ROOT)
            self.assertEqual(set(idx_local.catalogs.keys()), {"frob-synth"})
            ctrl = {
                "kind": "mutation",
                "target": "frob-synth::check",
                "feature": "synth-bug",
                "state": "runnable",
            }
            self.assertTrue(idx_local.check_control_state(ctrl)[0])

    def test_manifest_without_features_table_still_requires_planted_feature(self) -> None:
        with tempfile.TemporaryDirectory() as td:
            scratch = pathlib.Path(td)
            planted_dir = scratch / "crates" / "frob-nofeat" / "src"
            planted_dir.mkdir(parents=True)
            # Cargo.toml exists with no [features] section at all.
            (scratch / "crates" / "frob-nofeat" / "Cargo.toml").write_text(
                '[package]\nname = "frob-nofeat"\nversion = "0.1.0"\n',
                encoding="utf-8",
            )
            (planted_dir / "planted.rs").write_text(
                'pub const CATALOG: PlantedCatalog = PlantedCatalog {\n'
                '    crate_name: "frob-nofeat",\n'
                '    ids: &["live-bug"],\n'
                '    aliases: &[],\n'
                '};\n',
                encoding="utf-8",
            )
            idx = pc.PlantedCatalogIndex.load(scratch)
            ctrl_obl = {
                "kind": "mutation",
                "target": "frob-nofeat::foo",
                "feature": "live-bug",
                "state": "obligation",
            }
            self.assertFalse(idx.is_mutation_plantable(ctrl_obl))
            self.assertEqual(idx.check_control_state(ctrl_obl), (True, "obligation", "obligation"))
            ctrl_run = dict(ctrl_obl, state="runnable")
            self.assertEqual(idx.check_control_state(ctrl_run), (False, "runnable", "obligation"))

    def test_shortcut_targets_resolve_both_prefixes_and_fixture_dirs(self) -> None:
        # Live workspace shortcuts live under tests/fixtures/mission/shortcuts/ and controls.toml
        # spells targets with `frob_conformance::` (underscore); both prefixes must resolve.
        for n in range(1, 13):
            num = f"{n:02d}"
            for pfx in ("frob_conformance", "frob-conformance"):
                ctrl = {
                    "kind": "shortcut",
                    "target": f"{pfx}::fixtures::shortcuts::shortcut_{num}",
                }
                self.assertTrue(
                    self.index.is_non_mutation_plantable(ctrl),
                    f"expected live shortcut {pfx} shortcut_{num} to resolve",
                )
        missing = {
            "kind": "shortcut",
            "target": "frob_conformance::fixtures::shortcuts::shortcut_99",
        }
        self.assertFalse(self.index.is_non_mutation_plantable(missing))

        # Fallback crate-local shortcut directory must also resolve in synthetic workspaces.
        with tempfile.TemporaryDirectory() as td:
            scratch = pathlib.Path(td)
            sdir = scratch / "crates/frob-conformance/tests/fixtures/mission/shortcuts"
            sdir.mkdir(parents=True)
            (sdir / "77-demo.json").write_text("{}", encoding="utf-8")
            idx = pc.PlantedCatalogIndex.load(scratch)
            self.assertTrue(
                idx.is_non_mutation_plantable(
                    {"kind": "shortcut", "target": "frob_conformance::fixtures::shortcuts::shortcut_77"}
                )
            )

    def test_rust_block_comments_raw_strings_and_spaced_slices(self) -> None:
        src = (
            'const DOC: &str = r#"/* not a comment */"#;\n'
            'pub const CATALOG: PlantedCatalog = PlantedCatalog {\n'
            '    crate_name: "frob-demo",\n'
            '    ids: & [\n'
            '        // "line-commented-id",\n'
            '        /* outer /* "nested-commented-id" */ "block-commented-id" */\n'
            '        "real-id",\n'
            '    ],\n'
            '    aliases: & [\n'
            '        /* ("commented-alias", "real-id"), */\n'
            '        ("real-alias", "real-id"),\n'
            '    ],\n'
            '};\n'
        )
        cat = pc.parse_planted_catalog_rs(src, "frob-demo")
        self.assertEqual(cat.ids, frozenset({"real-id"}))
        self.assertEqual(cat.aliases, {"real-alias": "real-id"})
        self.assertFalse(cat.contains("nested-commented-id"))
        self.assertFalse(cat.contains("block-commented-id"))
        self.assertFalse(cat.contains("line-commented-id"))

    def test_fixture_paths_confined_to_workspace_root(self) -> None:
        with tempfile.TemporaryDirectory() as td:
            root = pathlib.Path(td) / "ws"
            outside = pathlib.Path(td) / "secret.json"
            outside.write_text("{}", encoding="utf-8")
            (root / "tests").mkdir(parents=True)
            inside = root / "tests" / "ok.json"
            inside.write_text("{}", encoding="utf-8")
            escaped_link = root / "tests" / "escape.json"
            escaped_link.symlink_to(outside)

            idx = pc.PlantedCatalogIndex.load(root)
            self.assertTrue(idx.is_non_mutation_plantable({"kind": "fixture", "fixture": "tests/ok.json"}))
            for bad in (
                str(outside),
                "/etc/hosts",
                "../secret.json",
                "tests/../../secret.json",
                "tests\\ok.json",
                "tests/escape.json",
            ):
                self.assertFalse(
                    idx.is_non_mutation_plantable({"kind": "fixture", "fixture": bad}),
                    f"fixture path {bad!r} must be rejected",
                )


if __name__ == "__main__":
    unittest.main()
