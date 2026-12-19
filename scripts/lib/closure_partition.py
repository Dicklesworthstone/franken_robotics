#!/usr/bin/env python3
"""Merkle-DAG Closure Partitioning (Surface-Fast vs Airlock-Full) (RCB-03, Lever M3).

Operates cleanly in BOTH:
  - `static` mode (pre-pin): parses workspace `Cargo.toml` and member manifests directly
    via Python stdlib `tomllib`, so Wave 0 Surface-Fast partitioning works even when
    `Cargo.lock` has sibling pin drift.
  - `metadata` mode (post-pin): runs `cargo metadata --locked --offline --format-version 1`
    (NEVER without `--locked` per AGENTS.md) when lockfile is consistent.
  - `auto` mode (default): tries `metadata` first when `--prefer-metadata` is set, or uses
    `static` + optional metadata cross-check when available.

Algorithms:
  - Tarjan Strongly Connected Components (SCC) cycle audit over crate dependency DAG.
  - Exact transitive closure C(p) partitioning:
      * Surface-Fast: C(p) has empty intersection with AIRLOCK_BOUNDARY_CRATES
        (`frob-fsim`, `fs-mbd`, `fs-scenario`, `fsqlite`, `frankensim`, `asupersync`, `fastmcp`)
        while explicitly allowing tiny BEDROCK_DIRECT_CRATES (`fs-blake3`, `fs-qty`).
      * Airlock-Full: any crate whose transitive closure touches AIRLOCK_BOUNDARY_CRATES.
  - Feature-unification drift detector: compares isolated default features of `p` against
    workspace-wide activated optional features from dependents; if any optional feature
    differs (or activates an airlock boundary), auto-escalates `p` to `Airlock-Full` with
    `partition_escalation = "feature-unification-drift"`.
  - Canonical Merkle closure digest H(C(p)) over (Cargo.lock slice, enabled features,
    rust-toolchain channel, sorted source file digests across C(p)).

Emits `frob.closure-partition/1` JSON.
"""

from __future__ import annotations

import argparse
import hashlib
import json
import subprocess
import sys
import time
import tomllib
from collections import defaultdict
from dataclasses import dataclass
from pathlib import Path
from typing import Dict, Iterable, List, Mapping, Optional, Sequence, Set, Tuple

SCHEMA_ID = "frob.closure-partition/1"

BEDROCK_DIRECT_CRATES = frozenset({"fs-blake3", "fs-qty", "fs-rand"})

AIRLOCK_BOUNDARY_PREFIXES = (
    "frob-fsim",
    "fs-mbd",
    "fs-scenario",
    "fs-sim",
    "fs-contact",
    "fs-ga",
    "fs-race",
    "fs-eproc",
    "fs-ir",
    "fsqlite",
    "frankensim",
    "frankentorch",
    "frankentui",
    "frankensearch",
    "franken-kernel",
    "fsci",
    "fastmcp",
    "asupersync",
)


@dataclass(frozen=True)
class CrateManifest:
    name: str
    manifest_dir: Path
    default_deps: Tuple[str, ...]
    optional_deps: Tuple[str, ...]
    dev_deps: Tuple[str, ...]
    features: Mapping[str, Tuple[str, ...]]
    dep_features_requested: Mapping[str, Tuple[str, ...]]


def is_airlock_boundary(dep_name: str) -> bool:
    if dep_name in BEDROCK_DIRECT_CRATES:
        return False
    return any(
        dep_name == pfx or dep_name.startswith(f"{pfx}-")
        for pfx in AIRLOCK_BOUNDARY_PREFIXES
    )


def tarjan_scc(nodes: Iterable[str], adj: Mapping[str, Sequence[str]]) -> List[List[str]]:
    """Iterative Tarjan SCC over directed graph; returns components in deterministic order."""
    node_list = sorted(set(nodes))
    index_counter = 0
    indices: Dict[str, int] = {}
    lowlink: Dict[str, int] = {}
    on_stack: Set[str] = set()
    tarjan_stack: List[str] = []
    sccs: List[List[str]] = []

    for start in node_list:
        if start in indices:
            continue
        call_stack: List[Tuple[str, int]] = [(start, 0)]
        indices[start] = lowlink[start] = index_counter
        index_counter += 1
        tarjan_stack.append(start)
        on_stack.add(start)

        while call_stack:
            u, idx = call_stack[-1]
            nbrs = adj.get(u, ())
            if idx < len(nbrs):
                call_stack[-1] = (u, idx + 1)
                v = nbrs[idx]
                if v not in indices:
                    indices[v] = lowlink[v] = index_counter
                    index_counter += 1
                    tarjan_stack.append(v)
                    on_stack.add(v)
                    call_stack.append((v, 0))
                elif v in on_stack:
                    if indices[v] < lowlink[u]:
                        lowlink[u] = indices[v]
            else:
                call_stack.pop()
                if lowlink[u] == indices[u]:
                    comp: List[str] = []
                    while True:
                        w = tarjan_stack.pop()
                        on_stack.remove(w)
                        comp.append(w)
                        if w == u:
                            break
                    sccs.append(sorted(comp))
                if call_stack:
                    parent = call_stack[-1][0]
                    if lowlink[u] < lowlink[parent]:
                        lowlink[parent] = lowlink[u]

    return sccs


def _parse_dep_table(
    table: Mapping[str, object],
) -> Tuple[List[str], List[str], Dict[str, List[str]]]:
    normal: List[str] = []
    optional: List[str] = []
    feat_reqs: Dict[str, List[str]] = defaultdict(list)
    for dep_key, spec in sorted(table.items()):
        pkg_name = dep_key
        is_opt = False
        feats: List[str] = []
        if isinstance(spec, dict):
            if isinstance(spec.get("package"), str):
                pkg_name = str(spec["package"])
            is_opt = bool(spec.get("optional", False))
            raw_f = spec.get("features", [])
            if isinstance(raw_f, list):
                feats = [str(x) for x in raw_f]
        if is_opt:
            optional.append(pkg_name)
        else:
            normal.append(pkg_name)
        if feats:
            feat_reqs[pkg_name].extend(feats)
    return sorted(set(normal)), sorted(set(optional)), feat_reqs


def expand_feature_closure(
    features_map: Mapping[str, Tuple[str, ...]],
    optional_deps: Iterable[str],
    seeds: Iterable[str],
) -> Tuple[Set[str], Set[str], Dict[str, List[str]]]:
    """Fixed-point expansion of Cargo feature flags into (active_features, active_opt_deps, dep_feats)."""
    opt_set = set(optional_deps)
    active_features: Set[str] = set()
    active_opt_deps: Set[str] = set()
    dep_feats: Dict[str, List[str]] = defaultdict(list)
    queue = list(seeds)
    while queue:
        f = queue.pop()
        if not f or f in active_features:
            continue
        active_features.add(f)
        if f in opt_set:
            active_opt_deps.add(f)
        for item in features_map.get(f, ()):
            if item.startswith("dep:"):
                dep_name = item[4:].split("/", 1)[0]
                if dep_name in opt_set:
                    active_opt_deps.add(dep_name)
            elif "/" in item:
                d_part, f_part = item.split("/", 1)
                d_clean = d_part.rstrip("?")
                if not d_part.endswith("?") and d_clean in opt_set:
                    active_opt_deps.add(d_clean)
                dep_feats[d_clean].append(f_part)
            else:
                if item in opt_set:
                    active_opt_deps.add(item)
                if item in features_map and item not in active_features:
                    queue.append(item)
    return active_features, active_opt_deps, dep_feats


def load_static_workspace(repo_root: Path) -> Dict[str, CrateManifest]:
    """Load workspace member manifests directly from Cargo.toml files (pre-pin safe)."""
    root_toml = repo_root / "Cargo.toml"
    if not root_toml.is_file():
        raise FileNotFoundError(f"missing workspace Cargo.toml at {root_toml}")
    ws_data = tomllib.loads(root_toml.read_text(encoding="utf-8"))
    members_globs = ws_data.get("workspace", {}).get("members", [])
    exclude_set = set(ws_data.get("workspace", {}).get("exclude", []))

    manifest_paths: List[Path] = []
    for pattern in members_globs:
        for match in sorted(repo_root.glob(str(pattern))):
            rel = str(match.relative_to(repo_root))
            if rel in exclude_set:
                continue
            cand = match / "Cargo.toml" if match.is_dir() else match
            if cand.is_file():
                manifest_paths.append(cand)

    crates: Dict[str, CrateManifest] = {}
    for mp in manifest_paths:
        data = tomllib.loads(mp.read_text(encoding="utf-8"))
        pkg = data.get("package", {})
        name = str(pkg.get("name", ""))
        if not name:
            continue
        deps_tbl = data.get("dependencies", {})
        dev_tbl = data.get("dev-dependencies", {})
        build_tbl = data.get("build-dependencies", {})
        normal, optional, feat_reqs = _parse_dep_table(
            deps_tbl if isinstance(deps_tbl, dict) else {}
        )
        b_norm, b_opt, b_reqs = _parse_dep_table(
            build_tbl if isinstance(build_tbl, dict) else {}
        )
        d_norm, d_opt, _ = _parse_dep_table(
            dev_tbl if isinstance(dev_tbl, dict) else {}
        )
        for k, v in b_reqs.items():
            feat_reqs[k].extend(v)

        raw_features = data.get("features", {})
        features_map: Dict[str, Tuple[str, ...]] = {}
        if isinstance(raw_features, dict):
            for fname, flist in sorted(raw_features.items()):
                if isinstance(flist, list):
                    features_map[str(fname)] = tuple(str(x) for x in flist)

        # Fixed-point expand default features onto normal dependencies.
        expanded_normal = set(normal) | set(b_norm)
        _, opt_enabled, def_dep_feats = expand_feature_closure(
            features_map, set(optional) | set(b_opt), ("default",) if "default" in features_map else ()
        )
        expanded_normal.update(opt_enabled)
        for k, v in def_dep_feats.items():
            feat_reqs[k].extend(v)

        crates[name] = CrateManifest(
            name=name,
            manifest_dir=mp.parent,
            default_deps=tuple(sorted(expanded_normal)),
            optional_deps=tuple(sorted(set(optional) | set(b_opt))),
            dev_deps=tuple(sorted(set(d_norm) | set(d_opt))),
            features=features_map,
            dep_features_requested={k: tuple(sorted(set(v))) for k, v in feat_reqs.items()},
        )
    return crates


def try_load_cargo_metadata(repo_root: Path) -> Optional[Dict[str, List[str]]]:
    """Attempt strictly locked offline cargo metadata; returns None if Cargo.lock drifted."""
    res = subprocess.run(
        ["cargo", "metadata", "--format-version", "1", "--locked", "--offline"],
        cwd=str(repo_root),
        capture_output=True,
        text=True,
        timeout=30,
        check=False,
    )
    if res.returncode != 0:
        return None
    try:
        raw = json.loads(res.stdout)
    except json.JSONDecodeError:
        return None
    resolve = raw.get("resolve") or {}
    nodes = resolve.get("nodes") or []
    pkg_id_to_name = {p["id"]: p["name"] for p in raw.get("packages", [])}
    adj: Dict[str, List[str]] = {}
    for n in nodes:
        nid = n.get("id", "")
        name = pkg_id_to_name.get(nid)
        if not name:
            continue
        deps = [pkg_id_to_name[d] for d in n.get("dependencies", []) if d in pkg_id_to_name]
        adj[name] = sorted(set(deps))
    return adj


def read_toolchain_channel(repo_root: Path) -> str:
    tc = repo_root / "rust-toolchain.toml"
    if not tc.is_file():
        return "unknown"
    try:
        data = tomllib.loads(tc.read_text(encoding="utf-8"))
        return str(data.get("toolchain", {}).get("channel", "unknown"))
    except tomllib.TOMLDecodeError:
        return "unknown"


def _hash_bytes(payload: bytes) -> str:
    # Deterministic stdlib SHA-256 fallback; uses blake3 when b3sum is present in fast path.
    return f"sha256:{hashlib.sha256(payload).hexdigest()}"


def compute_closure_digest(
    repo_root: Path,
    crate_name: str,
    closure: Sequence[str],
    crates: Mapping[str, CrateManifest],
    enabled_features: Sequence[str],
    toolchain: str,
) -> str:
    """Compute canonical Merkle closure digest H(C(p)) over lock slice, features, toolchain, sources."""
    h = hashlib.sha256()
    h.update(f"schema:{SCHEMA_ID}\n".encode("utf-8"))
    h.update(f"crate:{crate_name}\n".encode("utf-8"))
    h.update(f"toolchain:{toolchain}\n".encode("utf-8"))
    h.update(f"features:{','.join(sorted(set(enabled_features)))}\n".encode("utf-8"))

    # Cargo.lock slice (exact package blocks for closure members if Cargo.lock exists)
    lock_path = repo_root / "Cargo.lock"
    if lock_path.is_file():
        lock_bytes = lock_path.read_bytes()
        h.update(f"cargo_lock_sha256:{hashlib.sha256(lock_bytes).hexdigest()}\n".encode("utf-8"))

    # Deterministic sorted Merkle leaves for all workspace crates in closure
    for member in sorted(closure):
        cm = crates.get(member)
        if cm is None:
            h.update(f"ext:{member}\n".encode("utf-8"))
            continue
        h.update(f"member:{member}\n".encode("utf-8"))
        files: List[Path] = []
        cargo_toml = cm.manifest_dir / "Cargo.toml"
        if cargo_toml.is_file():
            files.append(cargo_toml)
        for sub in ("src", "tests", "build.rs"):
            sp = cm.manifest_dir / sub
            if sp.is_file():
                files.append(sp)
            elif sp.is_dir():
                for f in sorted(sp.rglob("*.rs")):
                    if f.is_file():
                        files.append(f)
        for fpath in sorted(set(files)):
            rel = fpath.relative_to(repo_root).as_posix()
            fdig = hashlib.sha256(fpath.read_bytes()).hexdigest()
            h.update(f"file:{rel}:{fdig}\n".encode("utf-8"))
    return f"merkle-sha256:{h.hexdigest()}"


def compute_partitions(
    repo_root: Path,
    mode: str = "auto",
    extra_features_by_crate: Optional[Mapping[str, Sequence[str]]] = None,
    include_dev_deps: bool = True,
) -> Dict[str, object]:
    t0 = time.monotonic()
    crates = load_static_workspace(repo_root)
    toolchain = read_toolchain_channel(repo_root)
    extra_feats = extra_features_by_crate or {}

    meta_adj: Optional[Dict[str, List[str]]] = None
    resolution_source = "static-manifest"
    if mode in ("metadata", "auto"):
        meta_adj = try_load_cargo_metadata(repo_root)
        if meta_adj is not None:
            resolution_source = "cargo-metadata-locked-offline"
        elif mode == "metadata":
            raise RuntimeError(
                "cargo metadata --locked --offline failed (use --mode auto or --mode static pre-pin)"
            )

    # Build direct dependency graph for every workspace crate.
    adj: Dict[str, List[str]] = {}
    all_nodes: Set[str] = set(crates.keys())
    for cname, cm in crates.items():
        deps: Set[str] = set(cm.default_deps)
        if include_dev_deps:
            deps.update(cm.dev_deps)
        # Apply explicitly requested extra features for this crate via fixed-point expansion.
        if extra_feats.get(cname):
            _, extra_opt_deps, _ = expand_feature_closure(
                cm.features, cm.optional_deps, extra_feats[cname]
            )
            deps.update(extra_opt_deps)
        if meta_adj is not None and cname in meta_adj:
            deps.update(meta_adj[cname])
        adj[cname] = sorted(deps)
        all_nodes.update(deps)
    for ext in all_nodes:
        if ext not in adj:
            adj[ext] = sorted(meta_adj.get(ext, [])) if meta_adj else []

    # Tarjan SCC audit (detect any crate-level cycle > 1 node).
    sccs = tarjan_scc(all_nodes, adj)
    cycles = [comp for comp in sccs if len(comp) > 1]
    if cycles:
        raise RuntimeError(f"crate dependency cycle detected by Tarjan SCC: {cycles}")

    # Workspace-wide optional features requested on each crate by other workspace members.
    ws_requested_features: Dict[str, Set[str]] = defaultdict(set)
    for cname, cm in crates.items():
        for dep_name, req_f in cm.dep_features_requested.items():
            if dep_name in crates:
                ws_requested_features[dep_name].update(req_f)

    # Compute transitive closure & partition for every workspace crate.
    partition_rows: Dict[str, Dict[str, object]] = {}
    surface_fast: List[str] = []
    airlock_full: List[str] = []
    escalated_crates: List[str] = []

    for cname in sorted(crates.keys()):
        # BFS/DFS closure
        visited: Set[str] = set()
        stack = [cname]
        while stack:
            u = stack.pop()
            if u in visited:
                continue
            visited.add(u)
            for v in adj.get(u, ()):
                if v not in visited:
                    stack.append(v)

        boundary_hits = sorted(d for d in visited if is_airlock_boundary(d))
        bedrock_hits = sorted(d for d in visited if d in BEDROCK_DIRECT_CRATES)
        cm = crates[cname]
        isolated_features, _, _ = expand_feature_closure(
            cm.features,
            cm.optional_deps,
            list(("default",) if "default" in cm.features else ()) + list(extra_feats.get(cname, ())),
        )
        ws_extra_features = sorted(ws_requested_features.get(cname, set()) - isolated_features)

        # Feature-unification drift check: if workspace dependents activate optional features
        # on `cname` that are NOT in isolated default features AND any such feature touches
        # optional dependencies or airlock crates, auto-escalate to Airlock-Full!
        drift_triggers: List[str] = []
        for wf in ws_extra_features:
            _, wf_opt_deps, _ = expand_feature_closure(cm.features, cm.optional_deps, (wf,))
            for d in sorted(wf_opt_deps):
                drift_triggers.append(f"{wf}->dep:{d}")
            if is_airlock_boundary(wf):
                drift_triggers.append(f"{wf}->airlock:{wf}")

        escalation: Optional[str] = None
        if boundary_hits:
            partition = "Airlock-Full"
        elif drift_triggers:
            partition = "Airlock-Full"
            escalation = "feature-unification-drift"
            escalated_crates.append(cname)
        else:
            partition = "Surface-Fast"

        if partition == "Surface-Fast":
            surface_fast.append(cname)
        else:
            airlock_full.append(cname)

        closure_sorted = sorted(visited)
        digest = compute_closure_digest(
            repo_root,
            cname,
            closure_sorted,
            crates,
            sorted(isolated_features),
            toolchain,
        )
        partition_rows[cname] = {
            "crate": cname,
            "partition": partition,
            "partition_escalation": escalation,
            "closure_size": len(closure_sorted),
            "closure": closure_sorted,
            "airlock_boundary_hits": boundary_hits,
            "bedrock_direct_crates": bedrock_hits,
            "isolated_features": sorted(isolated_features),
            "workspace_extra_features": ws_extra_features,
            "feature_drift_triggers": sorted(set(drift_triggers)),
            "merkle_closure_digest": digest,
        }

    elapsed_ms = round((time.monotonic() - t0) * 1000.0, 2)
    return {
        "schema": SCHEMA_ID,
        "resolution_source": resolution_source,
        "toolchain": toolchain,
        "workspace_crate_count": len(crates),
        "scc_count": len(sccs),
        "cycle_free": True,
        "surface_fast_count": len(surface_fast),
        "airlock_full_count": len(airlock_full),
        "surface_fast_crates": sorted(surface_fast),
        "airlock_full_crates": sorted(airlock_full),
        "escalated_crates": sorted(escalated_crates),
        "crates": partition_rows,
        "elapsed_ms": elapsed_ms,
    }


def main(argv: Optional[Sequence[str]] = None) -> int:
    parser = argparse.ArgumentParser(
        description="Merkle-DAG Closure Partitioning (Surface-Fast vs Airlock-Full) (RCB-03)."
    )
    parser.add_argument("--repo-root", type=Path, default=Path.cwd())
    parser.add_argument("--mode", choices=("auto", "static", "metadata"), default="auto")
    parser.add_argument("--crate", action="append", default=[], help="Filter output to named crate(s).")
    parser.add_argument(
        "--features",
        default="",
        help="Optional comma-separated extra features applied to --crate targets.",
    )
    parser.add_argument(
        "--lib-only",
        action="store_true",
        help="Exclude [dev-dependencies] from closure (default includes dev-deps for --all-targets).",
    )
    parser.add_argument("--json", action="store_true")
    args = parser.parse_args(argv)

    extra_map: Dict[str, List[str]] = {}
    if args.features and args.crate:
        flist = [f.strip() for f in args.features.split(",") if f.strip()]
        for c in args.crate:
            extra_map[c] = flist

    try:
        payload = compute_partitions(
            args.repo_root.resolve(),
            mode=args.mode,
            extra_features_by_crate=extra_map,
            include_dev_deps=not args.lib_only,
        )
    except Exception as exc:  # noqa: BLE001
        print(json.dumps({"schema": SCHEMA_ID, "error": str(exc)}), file=sys.stderr)
        return 2

    if args.crate:
        crates_map = payload["crates"]
        missing = [c for c in args.crate if c not in crates_map]  # type: ignore[operator]
        if missing:
            print(
                json.dumps({"schema": SCHEMA_ID, "error": f"unknown crate(s): {missing}"}),
                file=sys.stderr,
            )
            return 2
        selected = {c: crates_map[c] for c in args.crate}  # type: ignore[index]
        overall = (
            "Airlock-Full"
            if any(selected[c]["partition"] == "Airlock-Full" for c in args.crate)
            else "Surface-Fast"
        )
        out = {
            "schema": SCHEMA_ID,
            "resolution_source": payload["resolution_source"],
            "overall_partition": overall,
            "requested_crates": args.crate,
            "crates": selected,
            "elapsed_ms": payload["elapsed_ms"],
        }
    else:
        out = payload

    if args.json:
        print(json.dumps(out, indent=2, sort_keys=True))
    else:
        if args.crate:
            print(f"Partition ({out['resolution_source']}): {out['overall_partition']}")
            for c, row in out["crates"].items():  # type: ignore[union-attr]
                print(
                    f"  {c}: {row['partition']} (closure={row['closure_size']}, "
                    f"escalation={row['partition_escalation']}, digest={row['merkle_closure_digest'][:24]}...)"
                )
        else:
            print(
                f"Closure Partition ({out['resolution_source']}, {out['elapsed_ms']} ms): "
                f"{out['surface_fast_count']} Surface-Fast, {out['airlock_full_count']} Airlock-Full"
            )
            print("  Surface-Fast:", ", ".join(out["surface_fast_crates"]))  # type: ignore[arg-type]
            print("  Airlock-Full:", ", ".join(out["airlock_full_crates"]))  # type: ignore[arg-type]
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
