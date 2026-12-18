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


if __name__ == "__main__":
    unittest.main()
