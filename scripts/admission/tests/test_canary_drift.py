"""Unit & adversarial negative-control tests for scripts/admission/canary_drift.py (RCB-11 / RCB-T01)."""
from __future__ import annotations

import hashlib
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

ADMISSION_DIR = Path(__file__).resolve().parents[1]
if str(ADMISSION_DIR) not in sys.path:
    sys.path.insert(0, str(ADMISSION_DIR))

import canary_drift


def _init_git_repo(path: Path, files: dict[str, str], msg: str = "init") -> str:
    path.mkdir(parents=True, exist_ok=True)
    subprocess.run(["git", "-C", str(path), "init", "-q"], timeout=30, check=True)
    subprocess.run(["git", "-C", str(path), "config", "user.email", "canary@example.test"], timeout=30, check=True)
    subprocess.run(["git", "-C", str(path), "config", "user.name", "Canary Test"], timeout=30, check=True)
    return _commit_files(path, files, msg)


def _commit_files(path: Path, files: dict[str, str], msg: str) -> str:
    for rel, content in files.items():
        fp = path / rel
        fp.parent.mkdir(parents=True, exist_ok=True)
        fp.write_text(content, encoding="utf-8")
    subprocess.run(["git", "-C", str(path), "add", "."], timeout=30, check=True)
    git = ["git", "-C", str(path)]
    tree = subprocess.check_output([*git, "write-tree"], text=True, timeout=30).strip()
    head = (path / ".git/HEAD").read_text().strip()
    parents = [] if head.startswith("ref:") else ["-p", head]
    rev = subprocess.check_output(
        [*git, "commit-tree", tree, *parents, "-m", msg], text=True, timeout=30
    ).strip()
    subprocess.run([*git, "update-ref", "--no-deref", "HEAD", rev], check=True, timeout=30)
    return rev


class CanaryDriftTests(unittest.TestCase):
    def setUp(self) -> None:
        self.root = Path(
            tempfile.mkdtemp(
                prefix="frob-canary-unit-", dir=canary_drift.fsim_candidate.admission_scratch_dir()
            )
        )
        self.scratch = self.root / "scratch"
        self.scratch.mkdir()

    def _base_files(self, toolchain: str = "nightly-2026-08-31", dep_ver: str = "=0.6.0") -> dict[str, str]:
        return {
            "rust-toolchain.toml": f'[toolchain]\nchannel = "{toolchain}"\n',
            "Cargo.toml": (
                '[package]\nname = "demo-sib"\nversion = "0.1.0"\nedition = "2024"\n'
                f'[dependencies]\nasupersync = "{dep_ver}"\n'
            ),
            "src/lib.rs": "pub mod core_api;\npub fn hello() -> u32 { core_api::val() }\n",
            "src/core_api.rs": "pub fn val() -> u32 { 42 }\n",
        }

    def test_fast_forward_compatible_and_dirty_tree_isolation(self) -> None:
        repo = self.root / "sib_ff"
        pin = _init_git_repo(repo, self._base_files(), "pin")
        _commit_files(
            repo,
            {"src/core_api.rs": "pub fn val() -> u32 { 43 }\npub fn extra() -> u32 { 1 }\n"},
            "ff-additive",
        )
        # Plant uncommitted syntax garbage + missing mod declaration in working tree (Rule 10 control!)
        dirty_file = repo / "src" / "lib.rs"
        dirty_before = "pub mod nonexistent_dirty_mod;\nSYNTAX GARBAGE {{{{{"
        dirty_file.write_text(dirty_before, encoding="utf-8")
        dirty_hash_before = hashlib.sha256(dirty_file.read_bytes()).hexdigest()

        res = canary_drift.classify_sibling(
            fid="FD-TEST-FF",
            name="demo-sib",
            repo_path=repo,
            pin_rev=pin,
            expected_toolchain="nightly-2026-08-31",
            reference_deps={"asupersync": "=0.6.0"},
            scratch_root=self.scratch,
        )
        self.assertEqual(res["git_drift_class"], "fast-forward")
        self.assertEqual(res["compat_class"], "fast-forward-compatible")
        self.assertEqual(res["commits_ahead"], 1)
        self.assertTrue(res["dirty_worktree_detected"])
        self.assertTrue(res["dirty_worktree_ignored"])
        self.assertEqual(res["ast_missing_mods"], [])
        # Sibling working tree MUST remain completely untouched (Rule 10)
        self.assertEqual(hashlib.sha256(dirty_file.read_bytes()).hexdigest(), dirty_hash_before)

    def test_api_breaking_missing_mod_and_removed_pub_mod(self) -> None:
        repo = self.root / "sib_api"
        pin = _init_git_repo(repo, self._base_files(), "pin")
        # Commit a broken out-of-line mod reference (E0583 analog) AND drop pub mod core_api
        _commit_files(
            repo,
            {"src/lib.rs": "pub mod missing_kitchen;\n"},
            "break-api-and-e0583",
        )

        res = canary_drift.classify_sibling(
            fid="FD-FSIM",
            name="demo-sib",
            repo_path=repo,
            pin_rev=pin,
            expected_toolchain="nightly-2026-08-31",
            reference_deps={"asupersync": "=0.6.0"},
            scratch_root=self.scratch,
        )
        self.assertEqual(res["git_drift_class"], "fast-forward")
        self.assertEqual(res["compat_class"], "api-breaking")
        self.assertTrue(any("missing_kitchen" in m for m in res["ast_missing_mods"]))
        self.assertIn("demo-sib::core_api", res["api_removed_pub_mods"])
        self.assertEqual(res["recommended_action"], "route-via-worker")

    def test_lock_conflicting_toolchain_and_dep_split(self) -> None:
        repo = self.root / "sib_lock"
        pin = _init_git_repo(repo, self._base_files(), "pin")
        _commit_files(
            repo,
            self._base_files(toolchain="nightly-2026-07-06", dep_ver="=0.7.0"),
            "bump-asupersync-and-toolchain",
        )

        res = canary_drift.classify_sibling(
            fid="FD-TEST-LOCK",
            name="demo-sib",
            repo_path=repo,
            pin_rev=pin,
            expected_toolchain="nightly-2026-08-31",
            reference_deps={"asupersync": "=0.6.0"},
            scratch_root=self.scratch,
        )
        self.assertEqual(res["compat_class"], "lock-conflicting")
        h1 = res["h1_obstructions"]
        self.assertTrue(any("toolchain-mismatch" in x for x in h1))
        self.assertTrue(any("asupersync" in x for x in h1))
        self.assertEqual(res["recommended_action"], "open-upstream-fd-bead")

    def test_diverged_and_unreachable_pin_never_classify_as_fast_forward(self) -> None:
        # Unreachable pin rev
        repo_unreach = self.root / "sib_unreach"
        _init_git_repo(repo_unreach, self._base_files(), "init")
        res_u = canary_drift.classify_sibling(
            fid="FD-TEST-UNREACH",
            name="demo-sib",
            repo_path=repo_unreach,
            pin_rev="0" * 40,
            expected_toolchain="nightly-2026-08-31",
            reference_deps={"asupersync": "=0.6.0"},
            scratch_root=self.scratch,
        )
        self.assertEqual(res_u["git_drift_class"], "diverged")
        self.assertNotEqual(res_u["compat_class"], "fast-forward-compatible")
        self.assertNotEqual(res_u["recommended_action"], "safe-advance")
        self.assertTrue(any("pin-unreachable" in x for x in res_u["h1_obstructions"]))

        # Retreated HEAD (HEAD is ancestor of pin_rev)
        repo_retreat = self.root / "sib_retreat"
        base_rev = _init_git_repo(repo_retreat, self._base_files(), "base")
        later_pin = _commit_files(
            repo_retreat,
            {"src/core_api.rs": "pub fn val() -> u32 { 44 }\n"},
            "later-pin",
        )
        subprocess.run(
            ["git", "-C", str(repo_retreat), "update-ref", "--no-deref", "HEAD", base_rev],
            check=True,
            timeout=30,
        )
        res_r = canary_drift.classify_sibling(
            fid="FD-TEST-RETREAT",
            name="demo-sib",
            repo_path=repo_retreat,
            pin_rev=later_pin,
            expected_toolchain="nightly-2026-08-31",
            reference_deps={"asupersync": "=0.6.0"},
            scratch_root=self.scratch,
        )
        self.assertEqual(res_r["git_drift_class"], "diverged")
        self.assertEqual(res_r["compat_class"], "diverged")
        self.assertEqual(res_r["recommended_action"], "open-upstream-fd-bead")

    def test_corrupt_toml_split_dep_versions_and_absolute_external_path_caught(self) -> None:
        # 1. Corrupt rust-toolchain.toml must fail closed as lock-conflicting
        repo_bad_tc = self.root / "sib_bad_tc"
        pin_tc = _init_git_repo(repo_bad_tc, self._base_files(), "pin")
        _commit_files(repo_bad_tc, {"rust-toolchain.toml": "[toolchain\nbroken"}, "corrupt-tc")
        res_tc = canary_drift.classify_sibling(
            fid="FD-TEST-BAD-TC",
            name="demo-sib",
            repo_path=repo_bad_tc,
            pin_rev=pin_tc,
            expected_toolchain="nightly-2026-08-31",
            reference_deps={"asupersync": "=0.6.0"},
            scratch_root=self.scratch,
        )
        self.assertEqual(res_tc["compat_class"], "lock-conflicting")
        self.assertTrue(any("invalid-toml: rust-toolchain.toml" in x for x in res_tc["h1_obstructions"]))

        # 2. Split dep versions across crates: crate a conflicts (=0.5.0), crate b matches (=0.6.0)
        repo_split = self.root / "sib_split_deps"
        files = self._base_files()
        files["crates/a/Cargo.toml"] = (
            '[package]\nname = "a"\nversion = "0.1.0"\n[dependencies]\nasupersync = "=0.5.0"\n'
        )
        files["crates/a/src/lib.rs"] = "pub fn a() {}\n"
        files["crates/b/Cargo.toml"] = (
            '[package]\nname = "b"\nversion = "0.1.0"\n[dependencies]\nasupersync = "=0.6.0"\n'
        )
        files["crates/b/src/lib.rs"] = "pub fn b() {}\n"
        files["crates/c/Cargo.toml"] = (
            '[package]\nname = "c"\nversion = "0.1.0"\n'
            '[dependencies]\next = { path = "/nonexistent/frob_abs_crate" }\n'
        )
        files["crates/c/src/lib.rs"] = "pub fn c() {}\n"
        pin_sp = _init_git_repo(repo_split, files, "pin")
        res_sp = canary_drift.classify_sibling(
            fid="FD-TEST-SPLIT",
            name="demo-sib",
            repo_path=repo_split,
            pin_rev=pin_sp,
            expected_toolchain="nightly-2026-08-31",
            reference_deps={"asupersync": "=0.6.0"},
            scratch_root=self.scratch,
            external_projects_root=self.root,
        )
        self.assertEqual(res_sp["compat_class"], "lock-conflicting")
        self.assertTrue(any("asupersync head==0.5.0" in x for x in res_sp["h1_obstructions"]))
        self.assertTrue(any("missing-external-path: /nonexistent/frob_abs_crate" in x for x in res_sp["h1_obstructions"]))

    def test_lexical_mod_check_catches_missing_after_cfg_and_ignores_comments_strings_inline(self) -> None:
        # 1. Missing mod immediately following #[cfg(feature = ...)] (<180 bytes) MUST be caught.
        repo_fail = self.root / "sib_cfg_failopen"
        files = self._base_files()
        files["src/extra.rs"] = "pub fn x() {}\n"
        files["src/lib.rs"] = (
            '#[cfg(feature = "extra")]\n'
            "pub mod extra;\n"
            "pub mod core_api;\n"
            "pub mod broken_missing_mod;\n"
        )
        pin = _init_git_repo(repo_fail, files, "pin")
        res = canary_drift.classify_sibling(
            fid="FD-TEST-CFG",
            name="demo-sib",
            repo_path=repo_fail,
            pin_rev=pin,
            expected_toolchain="nightly-2026-08-31",
            reference_deps={"asupersync": "=0.6.0"},
            scratch_root=self.scratch,
        )
        self.assertEqual(res["compat_class"], "api-breaking")
        self.assertTrue(any("broken_missing_mod" in m for m in res["ast_missing_mods"]), res["ast_missing_mods"])

        # 2. Inline mod { mod inner; }, block comments, and raw strings must NOT false-positive.
        repo_ok = self.root / "sib_inline_clean"
        files_ok = self._base_files()
        files_ok["src/outer/inner.rs"] = "pub fn inner() {}\n"
        files_ok["src/lib.rs"] = (
            "pub mod core_api;\n"
            "/* nested /* comment */\n"
            "mod fake_commented;\n"
            "*/\n"
            'pub const DOC: &str = r#"\nmod fake_in_raw_string;\n"#;\n'
            "pub mod outer { pub mod inner; }\n"
        )
        pin_ok = _init_git_repo(repo_ok, files_ok, "pin")
        res_ok = canary_drift.classify_sibling(
            fid="FD-TEST-INLINE",
            name="demo-sib",
            repo_path=repo_ok,
            pin_rev=pin_ok,
            expected_toolchain="nightly-2026-08-31",
            reference_deps={"asupersync": "=0.6.0"},
            scratch_root=self.scratch,
        )
        self.assertEqual(res_ok["compat_class"], "on-pin-clean", res_ok)
        self.assertEqual(res_ok["ast_missing_mods"], [])

    def test_nested_foundation_crate_inside_enclosing_git_repo_is_classified_not_missing(self) -> None:
        # Analogous to FD-FKER at ../asupersync/franken_kernel
        parent_repo = self.root / "asupersync_like"
        files = {
            "rust-toolchain.toml": '[toolchain]\nchannel = "nightly-2026-08-31"\n',
            "Cargo.toml": '[workspace]\nmembers = ["franken_kernel"]\n',
            "franken_kernel/Cargo.toml": '[package]\nname = "franken-kernel"\nversion = "0.1.0"\nedition = "2024"\n',
            "franken_kernel/src/lib.rs": "pub mod ids;\n",
            "franken_kernel/src/ids.rs": "pub struct TraceId;\n",
        }
        pin = _init_git_repo(parent_repo, files, "pin")
        res = canary_drift.classify_sibling(
            fid="FD-FKER",
            name="franken-kernel",
            repo_path=parent_repo / "franken_kernel",
            pin_rev=pin,
            expected_toolchain="nightly-2026-08-31",
            reference_deps={},
            scratch_root=self.scratch,
        )
        self.assertEqual(res["git_drift_class"], "on-pin", res)
        self.assertEqual(res["compat_class"], "on-pin-clean", res)
        self.assertEqual(res["ast_missing_mods"], [])


if __name__ == "__main__":
    unittest.main()
