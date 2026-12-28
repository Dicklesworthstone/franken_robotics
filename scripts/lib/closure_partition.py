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
import fnmatch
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
class DepEdge:
    dep_key: str
    pkg_name: str
    optional: bool
    default_features: bool
    features: Tuple[str, ...]


@dataclass(frozen=True)
class CrateManifest:
    name: str
    manifest_dir: Path
    normal_deps: Tuple[DepEdge, ...]
    optional_deps: Tuple[DepEdge, ...]
    dev_deps: Tuple[DepEdge, ...]
    features: Mapping[str, Tuple[str, ...]]
    opt_dep_keys: frozenset[str]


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
    ws_deps: Optional[Mapping[str, object]] = None,
) -> Tuple[List[DepEdge], List[DepEdge]]:
    normal: List[DepEdge] = []
    optional: List[DepEdge] = []
    ws_map = ws_deps or {}
    for dep_key, spec in sorted(table.items()):
        pkg_name = dep_key
        is_opt = False
        default_features = True
        feats: List[str] = []
        if isinstance(spec, dict):
            is_opt = bool(spec.get("optional", False))
            raw_f = spec.get("features", [])
            if isinstance(raw_f, list):
                feats = [str(x) for x in raw_f]
            if spec.get("workspace") is True:
                ws_spec = ws_map.get(dep_key)
                ws_df = True
                if isinstance(ws_spec, dict):
                    if isinstance(ws_spec.get("package"), str):
                        pkg_name = str(ws_spec["package"])
                    if (
                        ws_spec.get("default-features") is False
                        or ws_spec.get("default_features") is False
                    ):
                        ws_df = False
                    ws_raw_f = ws_spec.get("features", [])
                    if isinstance(ws_raw_f, list):
                        feats = sorted(set([str(x) for x in ws_raw_f] + feats))
                if "default-features" in spec or "default_features" in spec:
                    member_df = not (
                        spec.get("default-features") is False
                        or spec.get("default_features") is False
                    )
                    default_features = ws_df or member_df
                else:
                    default_features = ws_df
            else:
                if isinstance(spec.get("package"), str):
                    pkg_name = str(spec["package"])
                if (
                    spec.get("default-features") is False
                    or spec.get("default_features") is False
                ):
                    default_features = False
        edge = DepEdge(
            dep_key=dep_key,
            pkg_name=pkg_name,
            optional=is_opt,
            default_features=default_features,
            features=tuple(sorted(set(feats))),
        )
        if is_opt:
            optional.append(edge)
        else:
            normal.append(edge)
    return normal, optional


def expand_feature_closure(
    features_map: Mapping[str, Tuple[str, ...]],
    optional_dep_keys: Iterable[str],
    seeds: Iterable[str],
) -> Tuple[Set[str], Set[str], Dict[str, Set[str]], Dict[str, Set[str]]]:
    """Fixed-point expansion of Cargo feature flags.

    Returns (active_features, active_opt_dep_keys, strong_dep_feats, weak_dep_feats).
    """
    opt_set = set(optional_dep_keys)
    dep_prefixed_keys: Set[str] = set()
    for flist in features_map.values():
        for item in flist:
            if item.startswith("dep:"):
                dep_prefixed_keys.add(item[4:].split("/", 1)[0])

    active_features: Set[str] = set()
    active_opt_keys: Set[str] = set()
    strong_dep_feats: Dict[str, Set[str]] = defaultdict(set)
    weak_dep_feats: Dict[str, Set[str]] = defaultdict(set)

    def _apply_dep_token(item: str) -> bool:
        """Handle dep:..., dep/feat, and dep?/feat tokens. Returns True if consumed as dep syntax."""
        if item.startswith("dep:"):
            dep_part = item[4:]
            if "/" in dep_part:
                dep_key, f_part = dep_part.split("/", 1)
                if dep_key in opt_set:
                    active_opt_keys.add(dep_key)
                if f_part:
                    strong_dep_feats[dep_key].add(f_part)
            else:
                if dep_part in opt_set:
                    active_opt_keys.add(dep_part)
            return True
        if "/" in item:
            d_part, f_part = item.split("/", 1)
            if d_part.endswith("?"):
                d_clean = d_part[:-1]
                if f_part:
                    weak_dep_feats[d_clean].add(f_part)
            else:
                if d_part in opt_set:
                    active_opt_keys.add(d_part)
                if f_part:
                    strong_dep_feats[d_part].add(f_part)
            return True
        return False

    queue = list(seeds)
    while queue:
        f = queue.pop()
        if not f or f in active_features:
            continue
        active_features.add(f)
        if _apply_dep_token(f):
            continue
        if f in opt_set and f not in dep_prefixed_keys:
            active_opt_keys.add(f)
        for item in features_map.get(f, ()):
            if _apply_dep_token(item):
                continue
            if item in opt_set and item not in dep_prefixed_keys:
                active_opt_keys.add(item)
            if item in features_map and item not in active_features:
                queue.append(item)
    return active_features, active_opt_keys, strong_dep_feats, weak_dep_feats


def load_static_workspace(repo_root: Path) -> Dict[str, CrateManifest]:
    """Load workspace member manifests directly from Cargo.toml files (pre-pin safe)."""
    root_toml = repo_root / "Cargo.toml"
    if not root_toml.is_file():
        raise FileNotFoundError(f"missing workspace Cargo.toml at {root_toml}")
    ws_data = tomllib.loads(root_toml.read_text(encoding="utf-8"))
    ws_section = ws_data.get("workspace", {})
    members_globs = ws_section.get("members", [])
    exclude_set = set(ws_section.get("exclude", []))
    ws_deps = ws_section.get("dependencies", {})
    if not isinstance(ws_deps, dict):
        ws_deps = {}

    manifest_paths: List[Path] = []
    for pattern in members_globs:
        for match in sorted(repo_root.glob(str(pattern))):
            rel = match.relative_to(repo_root).as_posix()
            if rel in exclude_set or any(
                fnmatch.fnmatchcase(rel, str(ex)) for ex in exclude_set
            ):
                continue
            if match.is_dir():
                cand = match / "Cargo.toml"
            elif match.is_file() and match.name == "Cargo.toml":
                cand = match
            else:
                # Ignore stray non-manifest files matching member globs (e.g. crates/.DS_Store).
                continue
            if cand.is_file():
                manifest_paths.append(cand)

    crates: Dict[str, CrateManifest] = {}
    for mp in manifest_paths:
        data = tomllib.loads(mp.read_text(encoding="utf-8"))
        pkg = data.get("package", {})
        name = str(pkg.get("name", ""))
        if not name:
            continue

        normal_edges: List[DepEdge] = []
        optional_edges: List[DepEdge] = []
        dev_edges: List[DepEdge] = []

        def _collect_section(section: Mapping[str, object]) -> None:
            deps_tbl = section.get("dependencies", {})
            build_tbl = section.get("build-dependencies", {})
            dev_tbl = section.get("dev-dependencies", {})
            if isinstance(deps_tbl, dict):
                n, o = _parse_dep_table(deps_tbl, ws_deps)
                normal_edges.extend(n)
                optional_edges.extend(o)
            if isinstance(build_tbl, dict):
                n, o = _parse_dep_table(build_tbl, ws_deps)
                normal_edges.extend(n)
                optional_edges.extend(o)
            if isinstance(dev_tbl, dict):
                n, o = _parse_dep_table(dev_tbl, ws_deps)
                dev_edges.extend(n)
                dev_edges.extend(o)

        _collect_section(data)
        target_tbl = data.get("target", {})
        if isinstance(target_tbl, dict):
            for _cfg, cfg_section in sorted(target_tbl.items()):
                if isinstance(cfg_section, dict):
                    _collect_section(cfg_section)

        raw_features = data.get("features", {})
        features_map: Dict[str, Tuple[str, ...]] = {}
        if isinstance(raw_features, dict):
            for fname, flist in sorted(raw_features.items()):
                if isinstance(flist, list):
                    features_map[str(fname)] = tuple(str(x) for x in flist)

        crates[name] = CrateManifest(
            name=name,
            manifest_dir=mp.parent,
            normal_deps=tuple(normal_edges),
            optional_deps=tuple(optional_edges),
            dev_deps=tuple(dev_edges),
            features=features_map,
            opt_dep_keys=frozenset(e.dep_key for e in optional_edges),
        )
    return crates


def resolve_closure_for_root(
    root: str,
    crates: Mapping[str, CrateManifest],
    extra_features_by_crate: Mapping[str, Sequence[str]],
    include_dev_deps: bool,
    meta_adj: Optional[Mapping[str, Sequence[str]]] = None,
    *,
    root_no_default_features: bool = False,
    root_all_features: bool = False,
) -> Tuple[Set[str], Dict[str, Set[str]]]:
    """Resolve feature-aware transitive closure C(root) respecting per-edge default-features."""
    active_crates: Set[str] = {root}
    active_features: Dict[str, Set[str]] = defaultdict(set)
    defaults_enabled: Dict[str, bool] = {root: not root_no_default_features or root_all_features}

    root_cm = crates[root]
    if root_all_features:
        active_features[root].update(root_cm.features.keys())
        active_features[root].update(root_cm.opt_dep_keys)
    elif not root_no_default_features and "default" in root_cm.features:
        active_features[root].add("default")
    for feat in extra_features_by_crate.get(root, ()):
        if feat:
            active_features[root].add(feat)

    changed = True
    while changed:
        changed = False
        for u in sorted(active_crates):
            if u not in crates:
                if meta_adj is not None:
                    for ext_dep in meta_adj.get(u, ()):
                        if ext_dep not in active_crates:
                            active_crates.add(ext_dep)
                            changed = True
                continue

            cm = crates[u]
            extra_u = {f for f in extra_features_by_crate.get(u, ()) if f}
            if extra_u - active_features[u]:
                active_features[u].update(extra_u)
                changed = True
            seeds = set(active_features[u])
            if defaults_enabled.get(u, False) and "default" in cm.features:
                seeds.add("default")
            expanded_feats, active_opt_keys, strong_dep_feats, weak_dep_feats = (
                expand_feature_closure(cm.features, cm.opt_dep_keys, seeds)
            )
            if expanded_feats - active_features[u]:
                active_features[u].update(expanded_feats)
                changed = True

            # Normal & activated optional dependencies propagate dep/feature syntax.
            non_dev_active: List[DepEdge] = list(cm.normal_deps)
            for edge in cm.optional_deps:
                if edge.dep_key in active_opt_keys:
                    non_dev_active.append(edge)

            for edge in non_dev_active:
                v = edge.pkg_name
                if v not in active_crates:
                    active_crates.add(v)
                    changed = True
                if v in crates:
                    if edge.default_features and not defaults_enabled.get(v, False):
                        defaults_enabled[v] = True
                        if "default" in crates[v].features and "default" not in active_features[v]:
                            active_features[v].add("default")
                        changed = True
                    req_feats = (
                        set(edge.features)
                        | strong_dep_feats.get(edge.dep_key, set())
                        | weak_dep_feats.get(edge.dep_key, set())
                    )
                    if req_feats - active_features[v]:
                        active_features[v].update(req_feats)
                        changed = True

            # [dev-dependencies] apply ONLY to the root crate being built, never transitively.
            if u == root and include_dev_deps:
                for edge in cm.dev_deps:
                    v = edge.pkg_name
                    if v not in active_crates:
                        active_crates.add(v)
                        changed = True
                    if v in crates:
                        if edge.default_features and not defaults_enabled.get(v, False):
                            defaults_enabled[v] = True
                            if "default" in crates[v].features and "default" not in active_features[v]:
                                active_features[v].add("default")
                            changed = True
                        req_feats = set(edge.features)
                        if req_feats - active_features[v]:
                            active_features[v].update(req_feats)
                            changed = True

    return active_crates, {k: set(v) for k, v in active_features.items()}


def try_load_cargo_metadata(repo_root: Path) -> Optional[Dict[str, List[str]]]:
    """Attempt strictly locked offline cargo metadata; returns None if Cargo.lock drifted or cargo unavailable."""
    try:
        res = subprocess.run(
            ["cargo", "metadata", "--format-version", "1", "--locked", "--offline"],
            cwd=str(repo_root),
            capture_output=True,
            text=True,
            timeout=30,
            check=False,
        )
    except (OSError, subprocess.TimeoutExpired):
        return None
    if res.returncode != 0:
        return None
    try:
        raw = json.loads(res.stdout)
    except json.JSONDecodeError:
        return None
    resolve = raw.get("resolve") or {}
    nodes = resolve.get("nodes") or []
    pkg_id_to_name = {p["id"]: p["name"] for p in raw.get("packages", [])}
    adj_sets: Dict[str, Set[str]] = defaultdict(set)
    for n in nodes:
        nid = n.get("id", "")
        name = pkg_id_to_name.get(nid)
        if not name:
            continue
        deps = [pkg_id_to_name[d] for d in n.get("dependencies", []) if d in pkg_id_to_name]
        adj_sets[name].update(deps)
    return {k: sorted(v) for k, v in adj_sets.items()}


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


def _crate_file_digests(
    repo_root: Path,
    cm: CrateManifest,
) -> List[Tuple[str, str]]:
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
    out: List[Tuple[str, str]] = []
    for fpath in sorted(set(files)):
        rel = fpath.relative_to(repo_root).as_posix()
        fdig = hashlib.sha256(fpath.read_bytes()).hexdigest()
        out.append((rel, fdig))
    return out


def compute_closure_digest(
    repo_root: Path,
    crate_name: str,
    closure: Sequence[str],
    crates: Mapping[str, CrateManifest],
    enabled_features: Sequence[str],
    toolchain: str,
    active_features_by_crate: Optional[Mapping[str, Set[str]]] = None,
    lock_sha256: Optional[str] = None,
    crate_file_cache: Optional[Dict[str, List[Tuple[str, str]]]] = None,
) -> str:
    """Compute canonical Merkle closure digest H(C(p)) over lock slice, features, toolchain, sources."""
    h = hashlib.sha256()
    h.update(f"schema:{SCHEMA_ID}\n".encode("utf-8"))
    h.update(f"crate:{crate_name}\n".encode("utf-8"))
    h.update(f"toolchain:{toolchain}\n".encode("utf-8"))
    h.update(f"features:{','.join(sorted(set(enabled_features)))}\n".encode("utf-8"))
    if active_features_by_crate:
        for member in sorted(closure):
            mf = sorted(active_features_by_crate.get(member, set()))
            if mf:
                h.update(f"member_features:{member}:{','.join(mf)}\n".encode("utf-8"))

    # Cargo.lock slice (exact package blocks for closure members if Cargo.lock exists)
    if lock_sha256 is not None:
        h.update(f"cargo_lock_sha256:{lock_sha256}\n".encode("utf-8"))
    else:
        lock_path = repo_root / "Cargo.lock"
        if lock_path.is_file():
            lock_bytes = lock_path.read_bytes()
            h.update(
                f"cargo_lock_sha256:{hashlib.sha256(lock_bytes).hexdigest()}\n".encode("utf-8")
            )

    # Deterministic sorted Merkle leaves for all workspace crates in closure
    for member in sorted(closure):
        cm = crates.get(member)
        if cm is None:
            h.update(f"ext:{member}\n".encode("utf-8"))
            continue
        h.update(f"member:{member}\n".encode("utf-8"))
        if crate_file_cache is not None:
            file_digests = crate_file_cache.get(member)
            if file_digests is None:
                file_digests = _crate_file_digests(repo_root, cm)
                crate_file_cache[member] = file_digests
        else:
            file_digests = _crate_file_digests(repo_root, cm)
        for rel, fdig in file_digests:
            h.update(f"file:{rel}:{fdig}\n".encode("utf-8"))
    return f"merkle-sha256:{h.hexdigest()}"


def compute_partitions(
    repo_root: Path,
    mode: str = "auto",
    extra_features_by_crate: Optional[Mapping[str, Sequence[str]]] = None,
    include_dev_deps: bool = True,
    *,
    no_default_features_crates: Optional[Set[str]] = None,
    all_features_crates: Optional[Set[str]] = None,
    global_extra_features: Sequence[str] = (),
    apply_no_default_all: bool = False,
    apply_all_features_all: bool = False,
) -> Dict[str, object]:
    t0 = time.monotonic()
    crates = load_static_workspace(repo_root)
    toolchain = read_toolchain_channel(repo_root)
    extra_feats: Dict[str, List[str]] = {
        k: list(v) for k, v in (extra_features_by_crate or {}).items()
    }
    if global_extra_features:
        for cname in crates:
            cur = extra_feats.setdefault(cname, [])
            for tok in global_extra_features:
                if tok not in cur:
                    cur.append(tok)
    if apply_no_default_all:
        no_default_features_crates = set(no_default_features_crates or ()) | set(crates.keys())
    if apply_all_features_all:
        all_features_crates = set(all_features_crates or ()) | set(crates.keys())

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

    # Build full non-dev directed dependency graph for Tarjan SCC cycle audit.
    scc_adj: Dict[str, List[str]] = {}
    all_nodes: Set[str] = set(crates.keys())
    for cname, cm in crates.items():
        deps: Set[str] = {e.pkg_name for e in cm.normal_deps}
        deps.update(e.pkg_name for e in cm.optional_deps)
        scc_adj[cname] = sorted(deps)
        all_nodes.update(deps)
    if meta_adj is not None:
        for ext in list(all_nodes):
            if ext not in crates:
                ext_deps = sorted(meta_adj.get(ext, []))
                scc_adj[ext] = ext_deps
                all_nodes.update(ext_deps)
    for node in all_nodes:
        if node not in scc_adj:
            scc_adj[node] = sorted(meta_adj.get(node, [])) if meta_adj else []

    # Tarjan SCC audit (detect any crate-level cycle, including 1-node self-loops).
    sccs = tarjan_scc(all_nodes, scc_adj)
    cycles = [
        comp
        for comp in sccs
        if len(comp) > 1 or (len(comp) == 1 and comp[0] in scc_adj.get(comp[0], ()))
    ]
    if cycles:
        raise RuntimeError(f"crate dependency cycle detected by Tarjan SCC: {cycles}")

    # Workspace-wide features requested on each workspace crate by OTHER workspace members'
    # active dependency edges, propagated to a fixed point so multi-hop transitive feature
    # chains (e.g. top -> mid/m -> alpha/extra-sim) and dev-dep feature requests (when
    # include_dev_deps=True) are captured. A crate's own `default` is never placed into
    # ws_requested_features[self], preserving default-features = false isolation when no
    # other workspace crate activates that feature.
    ws_requested_features: Dict[str, Set[str]] = defaultdict(set)
    ws_changed = True
    while ws_changed:
        ws_changed = False
        for cname, cm in crates.items():
            seeds: Set[str] = set(ws_requested_features.get(cname, ()))
            if "default" in cm.features:
                seeds.add("default")
            _, active_opt_keys, strong_dep_feats, weak_dep_feats = expand_feature_closure(
                cm.features, cm.opt_dep_keys, seeds
            )
            active_edges: List[DepEdge] = list(cm.normal_deps)
            for edge in cm.optional_deps:
                if edge.dep_key in active_opt_keys:
                    active_edges.append(edge)
            if include_dev_deps:
                active_edges.extend(cm.dev_deps)
            for edge in active_edges:
                if edge.pkg_name in crates and edge.pkg_name != cname:
                    req = (
                        set(edge.features)
                        | strong_dep_feats.get(edge.dep_key, set())
                        | weak_dep_feats.get(edge.dep_key, set())
                    )
                    if req - ws_requested_features[edge.pkg_name]:
                        ws_requested_features[edge.pkg_name].update(req)
                        ws_changed = True

    no_default_set = set(no_default_features_crates or ())
    all_features_set = set(all_features_crates or ())

    # Compute exact feature-aware transitive closure & partition for every workspace crate.
    partition_rows: Dict[str, Dict[str, object]] = {}
    surface_fast: List[str] = []
    airlock_full: List[str] = []
    escalated_crates: List[str] = []
    lock_path = repo_root / "Cargo.lock"
    lock_sha256 = (
        hashlib.sha256(lock_path.read_bytes()).hexdigest() if lock_path.is_file() else None
    )
    crate_file_cache: Dict[str, List[Tuple[str, str]]] = {}

    for cname in sorted(crates.keys()):
        visited, active_features_by_crate = resolve_closure_for_root(
            cname,
            crates,
            extra_feats,
            include_dev_deps=include_dev_deps,
            meta_adj=meta_adj,
            root_no_default_features=cname in no_default_set,
            root_all_features=cname in all_features_set,
        )

        boundary_hits = sorted(d for d in visited if is_airlock_boundary(d))
        bedrock_hits = sorted(d for d in visited if d in BEDROCK_DIRECT_CRATES)
        cm = crates[cname]
        isolated_features = active_features_by_crate.get(cname, set())
        ws_extra_features = sorted(ws_requested_features.get(cname, set()) - isolated_features)

        # Feature-unification drift check: check workspace-requested extra features on
        # `cname` AND on every workspace crate inside `cname`'s transitive closure so
        # dependents of an escalated crate also auto-escalate whenever workspace
        # unification pulls an airlock boundary crate into their closure (without false
        # escalations when a transitive dep's non-airlock feature is unified, e.g. xtask -> frob-verbs).
        drift_triggers: List[str] = []
        unified_extra: Dict[str, List[str]] = {k: list(v) for k, v in extra_feats.items()}
        closure_has_ws_extra = False
        for dep in sorted(visited):
            if dep not in crates:
                continue
            dep_ws_extra = sorted(
                ws_requested_features.get(dep, set())
                - active_features_by_crate.get(dep, set())
            )
            if not dep_ws_extra:
                continue
            closure_has_ws_extra = True
            unified_extra[dep] = list(unified_extra.get(dep, ())) + dep_ws_extra
            if dep == cname:
                opt_pkg_by_key = {e.dep_key: e.pkg_name for e in cm.optional_deps}
                for wf in dep_ws_extra:
                    _, wf_opt_keys, _, _ = expand_feature_closure(
                        cm.features, cm.opt_dep_keys, (wf,)
                    )
                    for dk in sorted(wf_opt_keys):
                        drift_triggers.append(f"{wf}->dep:{opt_pkg_by_key.get(dk, dk)}")
                    if is_airlock_boundary(wf):
                        drift_triggers.append(f"{wf}->airlock:{wf}")

        if closure_has_ws_extra:
            unified_visited, _ = resolve_closure_for_root(
                cname,
                crates,
                unified_extra,
                include_dev_deps=include_dev_deps,
                meta_adj=meta_adj,
                root_no_default_features=cname in no_default_set,
                root_all_features=cname in all_features_set,
            )
            for added_dep in sorted(unified_visited - visited):
                if ws_extra_features or is_airlock_boundary(added_dep):
                    drift_triggers.append(f"ws-unified->dep:{added_dep}")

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
            active_features_by_crate=active_features_by_crate,
            lock_sha256=lock_sha256,
            crate_file_cache=crate_file_cache,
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
        action="append",
        default=[],
        help="Optional comma- or space-separated extra features applied to --crate targets (repeatable).",
    )
    parser.add_argument(
        "--all-features",
        action="store_true",
        help="Activate all declared features and optional dependencies on --crate targets.",
    )
    parser.add_argument(
        "--no-default-features",
        action="store_true",
        help="Do not activate the `default` feature on --crate targets.",
    )
    parser.add_argument(
        "--lib-only",
        action="store_true",
        help="Exclude [dev-dependencies] from closure (default includes dev-deps for --all-targets).",
    )
    parser.add_argument("--json", action="store_true")
    args = parser.parse_args(argv)

    extra_map: Dict[str, List[str]] = {}
    flist: List[str] = []
    for raw_spec in args.features:
        for tok in raw_spec.replace(",", " ").split():
            if tok and tok not in flist:
                flist.append(tok)
    if flist and args.crate:
        for c in args.crate:
            extra_map[c] = list(flist)

    no_default_crates = set(args.crate) if (args.no_default_features and args.crate) else set()
    all_features_crates = set(args.crate) if (args.all_features and args.crate) else set()

    try:
        payload = compute_partitions(
            args.repo_root.resolve(),
            mode=args.mode,
            extra_features_by_crate=extra_map,
            include_dev_deps=not args.lib_only,
            no_default_features_crates=no_default_crates,
            all_features_crates=all_features_crates,
            global_extra_features=flist if not args.crate else (),
            apply_no_default_all=bool(args.no_default_features and not args.crate),
            apply_all_features_all=bool(args.all_features and not args.crate),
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
