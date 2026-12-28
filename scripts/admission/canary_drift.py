#!/usr/bin/env python3
"""Dual-track non-mutating sibling compatibility canary (RCB-11, N33a-04, Rule 10).

Reads immutable `git archive` streams (and `git ls-tree`) of every sibling's pinned
commit AND current `HEAD` without touching local dirty working trees, without
mutating any sibling repository or `franken-stack.lock`, and without writing
inside the repository tree.

Classifies every sibling into:
  - N33a-04 git drift class: `on-pin`, `fast-forward`, `diverged`, `missing`
  - Operational compatibility class:
      * `on-pin-clean` / `fast-forward-compatible`
      * `api-breaking`   (AST missing `mod` files or removed workspace crates/public mods vs pin)
      * `lock-conflicting` (Cech H^1 toolchain / shared-dep / missing-external-pin obstruction)

Composes directly with `scripts/admission/fsim_candidate.py` (RCB-01).
"""
from __future__ import annotations

import argparse
import io
import json
import os
import re
import subprocess
import sys
import tarfile
import tomllib
from pathlib import Path
from typing import Dict, List, Optional, Set, Tuple

SCRIPT_DIR = Path(__file__).resolve().parent
if str(SCRIPT_DIR) not in sys.path:
    sys.path.insert(0, str(SCRIPT_DIR))

import fsim_candidate  # noqa: E402

SCHEMA_VERSION = "frob.canary-drift/1"
MOD_DECL_RE = re.compile(r"(?m)^\s*(?:pub(?:\([^)]*\))?\s+)?mod\s+([A-Za-z_][A-Za-z0-9_]*)\s*;")
PUB_MOD_RE = re.compile(r"(?m)^\s*pub\s+mod\s+([A-Za-z_][A-Za-z0-9_]*)\s*;")


def _scratch_root(explicit: Optional[Path] = None) -> Path:
    if explicit is not None:
        explicit.mkdir(parents=True, exist_ok=True)
        return explicit
    base = os.environ.get("BIG_SCRATCH") or os.environ.get("TMPDIR") or "/tmp"
    root = Path(base) / "frob-canary"
    root.mkdir(parents=True, exist_ok=True)
    return root


def _git(repo: Path, *args: str) -> subprocess.CompletedProcess[str]:
    return subprocess.run(
        ["git", "--no-optional-locks", "-C", str(repo), *args],
        capture_output=True,
        text=True,
        timeout=60,
        check=False,
    )


def _list_tree_files(repo: Path, rev: str) -> Tuple[bool, Set[str], str]:
    proc = _git(repo, "ls-tree", "-r", "--name-only", rev)
    if proc.returncode != 0:
        return False, set(), proc.stderr.strip()
    return True, {ln.strip() for ln in proc.stdout.splitlines() if ln.strip()}, ""


def _read_archived_files(repo: Path, rev: str, rel_paths: List[str]) -> Tuple[bool, Dict[str, bytes], str]:
    """Read selected paths from an immutable `git archive --format=tar` stream in memory."""
    if not rel_paths:
        return True, {}, ""
    out: Dict[str, bytes] = {}
    # Batch paths in chunks of 400 to stay well below ARG_MAX
    chunk_size = 400
    for i in range(0, len(rel_paths), chunk_size):
        batch = rel_paths[i : i + chunk_size]
        proc = subprocess.run(
            ["git", "--no-optional-locks", "-C", str(repo), "archive", "--format=tar", rev, "--", *batch],
            capture_output=True,
            timeout=120,
            check=False,
        )
        if proc.returncode != 0:
            return False, {}, proc.stderr.decode("utf-8", errors="replace").strip()
        try:
            with tarfile.open(fileobj=io.BytesIO(proc.stdout), mode="r:") as tf:
                for member in tf.getmembers():
                    if member.isfile():
                        fobj = tf.extractfile(member)
                        if fobj is not None:
                            norm_name = re.sub(r"^(?:\./)+", "", member.name)
                            out[norm_name] = fobj.read()
        except tarfile.TarError as exc:
            return False, {}, str(exc)
    return True, out, ""


def _inspect_rev(
    repo: Path,
    rev: str,
    *,
    check_all_rs_mods: bool = True,
    sub_prefix: str = "",
) -> Tuple[bool, str, Dict[str, List[str]], Optional[str], Dict[str, Set[str]], List[str], List[str], List[str]]:
    """Inspect an immutable commit revision via git ls-tree + streaming git archive."""
    ok_ls, all_files, err_ls = _list_tree_files(repo, rev)
    if not ok_ls:
        return False, err_ls, {}, None, {}, [], [], []

    scope_prefix = f"{sub_prefix.strip('/')}/" if sub_prefix.strip("/") else ""
    scoped_files = (
        {p for p in all_files if p.startswith(scope_prefix)} if scope_prefix else all_files
    )

    cargo_paths = sorted(p for p in scoped_files if p == "Cargo.toml" or p.endswith("/Cargo.toml"))
    tc_candidates = [f"{scope_prefix}rust-toolchain.toml", "rust-toolchain.toml"] if scope_prefix else ["rust-toolchain.toml"]
    tc_paths = [p for p in tc_candidates if p in all_files]
    lib_paths = sorted(
        p for p in scoped_files if p == "src/lib.rs" or p.endswith("/src/lib.rs") or p.endswith("/mod.rs")
    )
    if check_all_rs_mods:
        rs_paths = sorted(
            p for p in scoped_files
            if p.endswith(".rs")
            and "/src/" in f"/{p}"
            and "/tests/" not in f"/{p}"
            and "/examples/" not in f"/{p}"
            and "/benches/" not in f"/{p}"
            and "target/" not in p
        )
    else:
        rs_paths = lib_paths

    want = sorted(set(cargo_paths + tc_paths + lib_paths + rs_paths))
    ok_ar, blobs, err_ar = _read_archived_files(repo, rev, want)
    if not ok_ar:
        return False, err_ar, {}, None, {}, [], [], []

    toml_errors: List[str] = []
    toolchain: Optional[str] = None
    tc_key = next((p for p in tc_paths if p in blobs), None)
    if tc_key is not None:
        try:
            tc_doc = tomllib.loads(blobs[tc_key].decode("utf-8", errors="replace"))
            ch = tc_doc.get("toolchain", {}).get("channel")
            if isinstance(ch, str) and ch.strip():
                toolchain = ch
            else:
                toml_errors.append(f"invalid-toml: {tc_key} missing string toolchain.channel")
        except Exception as exc:
            toml_errors.append(f"invalid-toml: {tc_key}: {exc}")

    pkgs: Dict[str, List[str]] = {}
    dep_versions: Dict[str, Set[str]] = {}
    external_paths: List[str] = []

    for cp in cargo_paths:
        raw = blobs.get(cp)
        if raw is None:
            continue
        try:
            doc = tomllib.loads(raw.decode("utf-8", errors="replace"))
        except Exception as exc:
            toml_errors.append(f"invalid-toml: {cp}: {exc}")
            continue
        parent = str(Path(cp).parent)
        prefix = "" if parent == "." else f"{parent}/"
        pkg = doc.get("package", {})
        name = pkg.get("name")
        if isinstance(name, str) and name:
            lib_rel = f"{prefix}src/lib.rs"
            pub_mods: List[str] = []
            if lib_rel in blobs:
                src = blobs[lib_rel].decode("utf-8", errors="replace")
                pub_mods = sorted(set(PUB_MOD_RE.findall(src)))
            pkgs[name] = pub_mods

        for sec in (doc.get("dependencies", {}), doc.get("workspace", {}).get("dependencies", {})):
            if not isinstance(sec, dict):
                continue
            for dep_name, spec in sec.items():
                if isinstance(spec, str):
                    dep_versions.setdefault(dep_name, set()).add(spec)
                elif isinstance(spec, dict):
                    if isinstance(spec.get("version"), str):
                        dep_versions.setdefault(dep_name, set()).add(spec["version"])
                    if isinstance(spec.get("path"), str):
                        rel = spec["path"]
                        if os.path.isabs(rel):
                            external_paths.append(rel)
                        else:
                            norm = os.path.normpath(os.path.join(parent, rel))
                            if norm == ".." or norm.startswith("../"):
                                external_paths.append(norm)

    missing_mods: List[str] = []
    if check_all_rs_mods:
        for rp in rs_paths:
            raw = blobs.get(rp)
            if raw is None:
                continue
            text = raw.decode("utf-8", errors="replace")
            p_obj = Path(rp)
            stem = p_obj.stem
            parent_dir = "" if str(p_obj.parent) == "." else str(p_obj.parent)
            if stem in ("lib", "main", "mod"):
                base_dir = f"{parent_dir}/" if parent_dir else ""
                fallback_dir = None
            else:
                sub = f"{parent_dir}/{stem}" if parent_dir else stem
                base_dir = f"{sub}/"
                fallback_dir = f"{parent_dir}/" if parent_dir else ""
            try:
                primary_layouts = list(fsim_candidate._module_layouts(text, base_dir))
                fallback_layouts = (
                    list(fsim_candidate._module_layouts(text, fallback_dir))
                    if fallback_dir is not None
                    else [() for _ in primary_layouts]
                )
            except ValueError as exc:
                missing_mods.append(f"{rp}: lexical-error: {exc}")
                continue
            for layouts, fb_layouts in zip(primary_layouts, fallback_layouts):
                cands = tuple(dict.fromkeys((*layouts, *fb_layouts)))
                if not any(c in all_files for c in cands):
                    missing_mods.append(f"{rp}: missing module ({' or '.join(layouts)})")

    return True, "", pkgs, toolchain, dep_versions, sorted(set(external_paths)), missing_mods, toml_errors


def _resolve_git_repo(repo_path: Path) -> Tuple[Optional[Path], str]:
    """Return (git_root, sub_prefix) for a standalone repo or a nested crate inside an enclosing repo."""
    if (repo_path / ".git").exists():
        return repo_path.resolve(), ""
    if not repo_path.is_dir():
        return None, ""
    top = _git(repo_path, "rev-parse", "--show-toplevel")
    if top.returncode != 0:
        return None, ""
    git_root = Path(top.stdout.strip()).resolve()
    resolved = repo_path.resolve()
    if not resolved.is_relative_to(git_root):
        return None, ""
    rel = resolved.relative_to(git_root).as_posix()
    return git_root, ("" if rel == "." else rel)


def classify_sibling(
    *,
    fid: str,
    name: str,
    repo_path: Path,
    pin_rev: str,
    expected_toolchain: Optional[str],
    reference_deps: Dict[str, str],
    scratch_root: Path,
    external_projects_root: Optional[Path] = None,
) -> Dict[str, object]:
    """Classify one sibling repository without mutating it or reading its dirty working tree."""
    _ = scratch_root  # Reserved for optional out-of-tree receipts; archive stays in memory
    result: Dict[str, object] = {
        "id": fid,
        "name": name,
        "path": str(repo_path),
        "pin_rev": pin_rev,
        "head_rev": None,
        "git_drift_class": "missing",
        "compat_class": "missing",
        "commits_ahead": 0,
        "commits_behind": 0,
        "dirty_worktree_detected": False,
        "dirty_worktree_ignored": True,
        "ast_missing_mods": [],
        "api_removed_crates": [],
        "api_removed_pub_mods": [],
        "h1_obstructions": [],
        "recommended_action": "investigate-missing-sibling",
    }
    git_repo, sub_prefix = _resolve_git_repo(repo_path)
    if git_repo is None:
        return result

    head_proc = _git(git_repo, "rev-parse", "HEAD")
    if head_proc.returncode != 0:
        return result
    head_rev = head_proc.stdout.strip()
    result["head_rev"] = head_rev

    st = _git(git_repo, "status", "--porcelain")
    result["dirty_worktree_detected"] = bool(st.stdout.strip())

    pin_proc = _git(git_repo, "rev-parse", "--verify", f"{pin_rev}^{{commit}}")
    pin_reachable = pin_proc.returncode == 0
    full_pin = pin_proc.stdout.strip() if pin_reachable else pin_rev

    if pin_reachable and head_rev == full_pin:
        git_drift = "on-pin"
        ahead, behind = 0, 0
    elif pin_reachable:
        anc = _git(git_repo, "merge-base", "--is-ancestor", full_pin, head_rev)
        cnt_a = _git(git_repo, "rev-list", "--count", f"{full_pin}..{head_rev}")
        cnt_b = _git(git_repo, "rev-list", "--count", f"{head_rev}..{full_pin}")
        ahead = int(cnt_a.stdout.strip() or "0") if cnt_a.returncode == 0 else 0
        behind = int(cnt_b.stdout.strip() or "0") if cnt_b.returncode == 0 else 0
        git_drift = "fast-forward" if anc.returncode == 0 else "diverged"
    else:
        git_drift = "diverged"
        ahead, behind = 0, 0

    result["git_drift_class"] = git_drift
    result["commits_ahead"] = ahead
    result["commits_behind"] = behind

    ok_h, err_h, head_surface, head_tc, head_deps, head_ext_paths, head_missing_mods, head_toml_errors = _inspect_rev(
        git_repo, head_rev, check_all_rs_mods=True, sub_prefix=sub_prefix
    )
    if not ok_h:
        result["compat_class"] = "api-breaking"
        result["ast_missing_mods"] = [f"git-archive-head-failed: {err_h}"]
        result["recommended_action"] = "open-upstream-fd-bead"
        return result

    removed_crates: List[str] = []
    removed_pub_mods: List[str] = []
    ok_p = True
    err_p = ""
    if pin_reachable and head_rev != full_pin:
        ok_p, err_p, pin_surface, _, _, _, _, _ = _inspect_rev(
            git_repo, full_pin, check_all_rs_mods=False, sub_prefix=sub_prefix
        )
        if ok_p:
            for crate_name, pin_mods in sorted(pin_surface.items()):
                if crate_name not in head_surface:
                    removed_crates.append(crate_name)
                else:
                    head_mod_set = set(head_surface[crate_name])
                    for pm in pin_mods:
                        if pm not in head_mod_set:
                            removed_pub_mods.append(f"{crate_name}::{pm}")

    h1: List[str] = list(head_toml_errors)
    if expected_toolchain and head_tc and head_tc != expected_toolchain:
        h1.append(f"toolchain-mismatch: head={head_tc} != target={expected_toolchain}")
    for dep, ref_ver in sorted(reference_deps.items()):
        if dep in head_deps:
            v_ref = ref_ver.lstrip("=^~")
            for raw_ver in sorted(head_deps[dep]):
                v_head = raw_ver.lstrip("=^~")
                if v_head != v_ref:
                    h1.append(f"dep-version-conflict: {dep} head={raw_ver} != stack={ref_ver}")
    if external_projects_root is not None:
        for rel_ext in head_ext_paths:
            cand = Path(rel_ext) if os.path.isabs(rel_ext) else (git_repo / rel_ext).resolve()
            if not cand.exists():
                h1.append(f"missing-external-path: {rel_ext}")

    if not pin_reachable:
        h1.append(f"pin-unreachable: {pin_rev}")
    elif not ok_p:
        h1.append(f"pin-inspect-failed: {err_p}")

    result["ast_missing_mods"] = head_missing_mods
    result["api_removed_crates"] = removed_crates
    result["api_removed_pub_mods"] = removed_pub_mods
    result["h1_obstructions"] = h1

    if head_missing_mods or removed_crates or removed_pub_mods:
        result["compat_class"] = "api-breaking"
        result["recommended_action"] = "route-via-worker" if fid == "FD-FSIM" else "open-upstream-fd-bead"
    elif h1:
        result["compat_class"] = "lock-conflicting"
        result["recommended_action"] = "route-via-worker" if fid == "FD-FSIM" else "open-upstream-fd-bead"
    elif git_drift == "on-pin":
        result["compat_class"] = "on-pin-clean"
        result["recommended_action"] = "keep-pin"
    elif git_drift == "fast-forward" and pin_reachable and ok_p:
        result["compat_class"] = "fast-forward-compatible"
        result["recommended_action"] = "safe-advance"
    else:
        result["compat_class"] = "diverged"
        result["recommended_action"] = "route-via-worker" if fid == "FD-FSIM" else "open-upstream-fd-bead"

    return result


def scan_lockfile(repo_root: Path, scratch_root: Path) -> Dict[str, object]:
    """Run non-mutating compatibility canary across every path-backed foundation in franken-stack.lock."""
    lock_path = repo_root / "franken-stack.lock"
    lock_doc = tomllib.loads(lock_path.read_text(encoding="utf-8"))

    target_tc: Optional[str] = None
    tc_file = repo_root / "rust-toolchain.toml"
    if tc_file.is_file():
        tc_doc = tomllib.loads(tc_file.read_text(encoding="utf-8"))
        ch = tc_doc.get("toolchain", {}).get("channel")
        if isinstance(ch, str):
            target_tc = ch

    ref_deps: Dict[str, str] = {}
    for row in lock_doc.get("foundation", []):
        nm = row.get("name")
        ver = row.get("version")
        if isinstance(nm, str) and isinstance(ver, str):
            ref_deps[nm] = ver

    siblings: List[Dict[str, object]] = []
    counts = {
        "on-pin-clean": 0,
        "fast-forward-compatible": 0,
        "api-breaking": 0,
        "lock-conflicting": 0,
        "diverged": 0,
        "missing": 0,
    }
    for row in lock_doc.get("foundation", []):
        rel_path = row.get("path")
        pin_rev = row.get("git_rev")
        if not rel_path or not pin_rev:
            continue
        sib_path = (repo_root / rel_path).resolve()
        entry = classify_sibling(
            fid=str(row["id"]),
            name=str(row["name"]),
            repo_path=sib_path,
            pin_rev=str(pin_rev),
            expected_toolchain=target_tc,
            reference_deps=ref_deps,
            scratch_root=scratch_root,
            external_projects_root=repo_root.parent,
        )
        siblings.append(entry)
        cc = str(entry["compat_class"])
        counts[cc] = counts.get(cc, 0) + 1

    solver_coherent: Optional[bool] = None
    try:
        plan = fsim_candidate.solve_live_stack(repo_root)
        solver_coherent = bool(plan.get("coherent", False))
    except Exception:
        solver_coherent = None

    return {
        "schema": SCHEMA_VERSION,
        "repo_root": str(repo_root),
        "target_toolchain": target_tc,
        "sibling_count": len(siblings),
        "counts": counts,
        "stack_solver_coherent": solver_coherent,
        "siblings": siblings,
    }


def main(argv: Optional[List[str]] = None) -> int:
    ap = argparse.ArgumentParser(description="Non-mutating dual-track sibling compatibility canary (RCB-11).")
    ap.add_argument("--repo-root", default=str(Path(__file__).resolve().parents[2]))
    ap.add_argument("--scratch-dir", default=None)
    ap.add_argument("--json", action="store_true", help="Emit canonical JSON report")
    ap.add_argument("--out", default=None, help="Optional output file path")
    args = ap.parse_args(argv)

    repo_root = Path(args.repo_root).resolve()
    scratch = _scratch_root(Path(args.scratch_dir) if args.scratch_dir else None)
    report = scan_lockfile(repo_root, scratch)
    payload = json.dumps(report, indent=2, sort_keys=True) + "\n"

    if args.out:
        out_p = Path(args.out)
        out_p.parent.mkdir(parents=True, exist_ok=True)
        out_p.write_text(payload, encoding="utf-8")

    if args.json:
        sys.stdout.write(payload)
    else:
        c = report["counts"]
        print(
            f"canary_drift ({report['sibling_count']} siblings, target={report['target_toolchain']}): "
            f"on-pin={c['on-pin-clean']} ff-ok={c['fast-forward-compatible']} "
            f"api-breaking={c['api-breaking']} lock-conflicting={c['lock-conflicting']} "
            f"diverged={c['diverged']} missing={c['missing']}"
        )
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
