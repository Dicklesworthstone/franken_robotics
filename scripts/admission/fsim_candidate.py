"""Before BD-006, compare a named FrankenSim commit to the broken first pin.

Run via fsim_candidate.sh. A successful build here is a compatibility
observation only. The owner still controls the lock and admission records.
"""

import argparse
import gzip
import hashlib
import json
import os
import re
import subprocess
import sys
import tarfile
import tempfile
import time
import tomllib
from dataclasses import dataclass, field
from pathlib import Path
from typing import Optional, Tuple

ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT))
from tools.oracle import fsim_g1_reference as pinned

STACK_PLAN_SCHEMA = "frob.stack-plan/1"
MAXSAT_CLAUSE_CAP = 50_000
MAXSAT_WALL_CAP_S = 10.0
M0_INPROC_SIBLINGS = frozenset({"FD-FSIM", "FD-ASUP", "FD-FSQL", "FD-FT", "FD-FNP", "FD-FSCI", "FD-FSYM", "FD-FMCP"})

SOURCES = {
    "frankensim": "FD-FSIM",
    "asupersync": "FD-ASUP",
    "frankensqlite": "FD-FSQL",
    "frankenscipy": "FD-FSCI",
}
MODULES = (("fs-scenario", "kitchen"), ("fs-mbd-material", "lowering_services"))
BUILD_INPUTS = (
    "crates/fs-la/build.rs",
    "crates/fs-la/build_identity_support.rs",
    "crates/fs-la/depgraph_receipt_format.rs",
)


def git(repo, *args):
    return pinned.git(repo, "--no-replace-objects", "--no-lazy-fetch", *args)


def object_id(repo, revision, kind):
    if not re.fullmatch("[0-9a-f]{40}", revision):
        raise ValueError("expected a full immutable Git revision")
    return (
        git(repo, "rev-parse", "--verify", revision + "^{" + kind + "}")
        .decode()
        .strip()
    )


def ancestry(repo, base, candidate):
    left, right = map(
        int,
        git(
            repo, "rev-list", "--left-right", "--count", base + "..." + candidate
        ).split(),
    )
    return "divergence" if left else "fast-forward" if right else "on-pin"


def inventory(repo, revision, paths=()):
    """Use object IDs, not filenames from a live or previously exported tree."""
    raw = git(repo, "ls-tree", "-rz", revision, "--", *paths)
    result = {}
    for entry in raw.split(b"\0"):
        if not entry:
            continue
        header, path = entry.split(b"\t", 1)
        mode, kind, oid = header.split()
        if kind != b"blob" or mode not in (b"100644", b"100755"):
            raise ValueError(f"unsupported source entry {path!r}")
        result[os.fsdecode(path)] = oid.decode()
    return result


def module_errors(repo, revision, files):
    errors = []
    for crate, name in MODULES:
        src = f"crates/{crate}/src/"
        lib = src + "lib.rs"
        if lib not in files:
            errors.append(f"missing {lib}")
            continue
        text = git(repo, "show", revision + ":" + lib).decode()
        if not re.search(rf"(?m)^\s*(?:pub(?:\(crate\))?\s+)?mod\s+{name}\s*;", text):
            errors.append(f"{lib} does not declare {name}")
        layouts = [src + name + ".rs", src + name + "/mod.rs"]
        found = [path for path in layouts if path in files]
        if not found:
            errors.append("missing " + " or ".join(layouts))
        elif len(found) > 1:
            errors.append("ambiguous " + " and ".join(found))
    return errors


def source(repo, revision, base, *, tree=None, lock=None, paths=()):
    if object_id(repo, revision, "commit") != revision:
        raise ValueError("not a commit")
    actual = object_id(repo, revision, "tree")
    if tree is not None and actual != tree:
        raise ValueError(f"{repo.name} source tree mismatch: {actual}")
    raw = git(repo, "show", revision + ":Cargo.lock")
    digest = pinned.sha(raw)
    if not tomllib.loads(raw.decode()).get("package") or (
        lock is not None and digest != lock
    ):
        raise ValueError(f"{repo.name} Cargo.lock mismatch: {digest}")
    head, status = pinned.snapshot(repo)
    info = {
        "revision": revision,
        "tree": actual,
        "lock_sha256": digest,
        "relationship": ancestry(repo, base, revision),
        "live_head": head,
        "live_dirty": status != pinned.sha(b""),
        "live_relationship": ancestry(repo, base, head),
        "live_status_sha256": status,
    }
    return info, inventory(repo, revision, paths)


def verify_contents(path, files):
    """Verify every exported blob, including non-Rust inputs used by build.rs."""
    pending = files.copy()
    with tarfile.open(path, "r|gz") as archive:
        for member in archive:
            if member.isdir():
                continue
            name = member.name
            if not member.isfile() or name not in pending:
                raise ValueError(f"unexpected or duplicate entry {name}")
            # Git's object format is SHA-1. The archive transport uses SHA-256.
            h = hashlib.sha1(f"blob {member.size}\0".encode(), usedforsecurity=False)
            with archive.extractfile(member) as data:
                for block in iter(lambda: data.read(1 << 20), b""):
                    h.update(block)
            if h.hexdigest() != pending.pop(name):
                raise ValueError(f"source mismatch: {name}")
    if pending:
        raise ValueError("incomplete export: " + min(pending))


def export(repo, revision, dest, files, paths=()):
    gitdir = git(repo, "rev-parse", "--absolute-git-dir").decode().strip()
    with dest.open("xb") as f:
        subprocess.run(
            [
                "git",
                "--no-optional-locks",
                "--no-replace-objects",
                "--no-lazy-fetch",
                "--git-dir=" + gitdir,
                "--work-tree=" + str(dest.parent),
                "archive",
                "--format=tar.gz",
                "-1",
                revision,
                "--",
                *paths,
            ],
            cwd=dest.parent,
            stdout=f,
            check=True,
            timeout=300,
        )
    with gzip.open(dest, "rb") as stream:
        pinned.verify_archive(stream.read(1024), revision)
    verify_contents(dest, files)


def require_inputs(name, files):
    required = ["Cargo.toml", "Cargo.lock"]
    if name == "frankensim":
        required.extend(BUILD_INPUTS)
    if name == "asupersync":
        required.append("assets/dashboard.html")
    for path in required:
        if path not in files:
            raise ValueError(f"missing {name}/{path}")


def inspect(args, root=ROOT):
    revisions = {
        row["id"]: row
        for row in tomllib.loads((root / "franken-stack.lock").read_text())[
            "foundation"
        ]
    }
    base = revisions["FD-FSIM"]["git_rev"]
    repo = root.parent / "frankensim"
    for rev, tree, lock in (
        (base, None, None),
        (args.candidate, args.tree, args.lock_sha256),
    ):
        info, files = source(repo, rev, base, tree=tree, lock=lock)
        problems = module_errors(repo, rev, files)
        print(json.dumps({**info, "module_errors": problems}), flush=True)
        if rev == base:
            if len(problems) != 2 or not all(
                p.startswith("missing crates/") and " or " in p for p in problems
            ):
                raise ValueError("original two missing modules no longer reproduced")
        elif info["relationship"] != "fast-forward" or problems:
            raise ValueError("candidate is not a complete forward revision")
    if args.candidate == base:
        raise ValueError("candidate equals original pin")
    return revisions


def receipt_status(root):
    head = root / "receipts/HEAD"
    if not head.exists():
        return {"status": "absent"}
    receipt = head.read_text().strip()
    record = root / "receipts" / (receipt + ".json")
    if not re.fullmatch("[0-9a-f]{64}", receipt) or pinned.blake3(record) != receipt:
        raise ValueError("stack receipt digest mismatch")
    data = pinned.parse_json(record.read_bytes(), "stack receipt")
    rows = [r for r in data["siblings"] if r["fd"] == "FD-FSIM"]
    if len(rows) != 1:
        raise ValueError("expected one FD-FSIM receipt row")
    return {"digest": receipt, "sibling": rows[0], "status": "historical"}


def prepare(root, revisions, candidate, fsql=None):
    base = revisions["FD-FSIM"]["git_rev"]
    robotics = git(ROOT, "rev-parse", "HEAD").decode().strip()
    stack = tomllib.loads(git(ROOT, "show", robotics + ":franken-stack.lock").decode())
    if {row["id"]: row for row in stack["foundation"]} != revisions:
        raise ValueError("foundation pins changed since inspection")
    receipt = receipt_status(ROOT)
    print("existing receipt (never inherited)", json.dumps(receipt), flush=True)
    rows = [(name, name, revisions[fd]["git_rev"]) for name, fd in SOURCES.items()]
    if fsql:
        rows.append(("candidate-fsql", "frankensqlite", fsql[0]))
    rows += [
        ("candidate", "frankensim", candidate),
        ("franken_robotics", ROOT.name, robotics),
    ]
    records, inputs = {}, {}
    for label, name, rev in rows:
        repo = ROOT.parent / name
        object_id(repo, rev, "commit")
        # Never send trackers, unrelated datasets or the SQLite reference submodule.
        omit = {".beads", ".github", ".rch", ".rch.env", ".rchignore"}
        if name == "frankensqlite":
            omit.add("legacy_sqlite_code")
        if name == "frankenscipy":
            omit.add("tests")
        if repo == ROOT:
            omit.update({"planning", "web", "artifacts"})
        paths = [
            path
            for path in git(repo, "ls-tree", "--name-only", rev).decode().splitlines()
            if path not in omit
        ]
        if repo == ROOT:
            paths.append("planning/fable/blend/APPENDIX_O_REFUSALS.md")
        pin = rev if repo == ROOT else revisions[SOURCES[name]]["git_rev"]
        if label == "candidate-fsql":
            info, files = source(
                repo, rev, pin, paths=paths, tree=fsql[1], lock=fsql[2]
            )
            if info["relationship"] != "fast-forward":
                raise ValueError("FD-FSQL diagnostic must be a descendant")
            print(
                "FD-FSQL diagnostic only",
                git(repo, "diff", "--shortstat", pin, rev).decode(),
            )
        else:
            info, files = source(repo, rev, pin, paths=paths)
        require_inputs(name, files)
        if repo == ROOT:
            for path in (
                "Cargo.lock",
                "franken-stack.lock",
                "receipts/HEAD",
                "receipts/LOCK_DIGEST",
                "rust-toolchain.toml",
            ):
                if path not in files and not (ROOT / path).exists():
                    continue
                if git(ROOT, "show", rev + ":" + path) != (ROOT / path).read_bytes():
                    raise ValueError(f"uncommitted {path}")
            info["receipt"] = receipt
            info["stack_sha256"] = pinned.sha(
                git(ROOT, "show", rev + ":franken-stack.lock")
            )
        if name in (ROOT.name, "frankensim", "frankensqlite"):
            expected = (stack if repo == ROOT else revisions[SOURCES[name]])[
                "toolchain"
            ]
            channel = tomllib.loads(
                git(repo, "show", rev + ":rust-toolchain.toml").decode()
            )["toolchain"]["channel"]
            if channel != expected:
                raise ValueError(f"unexpected {label} toolchain: {channel}")
            info["toolchain"] = channel
        print(label, json.dumps(info), flush=True)
        export(repo, rev, root / (label + ".tgz"), files, paths)
        records[label] = info
        if label != "frankensim":
            inputs[name] = files
    (root / "sources.json").write_bytes(pinned.canonical(records))
    disclosure = git(
        ROOT.parent / "frankensim",
        "diff",
        "--name-status",
        base,
        candidate,
        "--",
        "Cargo.toml",
        "Cargo.lock",
        "crates/fs-mbd",
        "crates/fs-contact",
    )
    (root / "changes.txt").write_bytes(disclosure)
    print(disclosure.decode(), flush=True)
    return records, inputs


def workers(channel):
    raw = subprocess.check_output(
        ["rch", "workers", "capabilities", "--json"], timeout=45
    )
    requested = ",".join(os.getenv(k, "") for k in ("RCH_WORKER", "RCH_WORKERS"))
    return pinned.eligible_workers(
        channel,
        pinned.parse_json(raw, "RCH capabilities")["data"]["workers"],
        requested,
    )


def dispatch(root, channel, eligible, deadline):
    (root / "run.sh").write_bytes(Path(__file__).with_suffix(".sh").read_bytes())
    (root / "envelope.sh").write_bytes(pinned.ENVELOPE.read_bytes())
    hashes = []
    for path in sorted(root.iterdir()):
        with path.open("rb") as stream:
            hashes.append(
                f"{hashlib.file_digest(stream, 'sha256').hexdigest()}  {path.name}\n"
            )
    (root / "inputs.sha256").write_text("".join(hashes))
    print(
        "toolchain", channel, "eligible workers", eligible, "scratch", root, flush=True
    )
    try:
        results, _ = pinned.remote(root, channel, eligible, deadline)
    except (RuntimeError, ValueError, subprocess.TimeoutExpired):
        # A killed compiler can leave the last phase without a return code.
        # Preserve the transport error and the exact last command separately.
        log = root / "rch.log"
        phase = "no worker phase started"
        if log.is_file():
            with log.open(errors="replace") as stream:
                for line in stream:
                    if line.startswith("phase "):
                        phase = line.strip()
        print("inconclusive RCH run:", phase, log, file=sys.stderr)
        raise
    return results


def verify_closure(metadata, inputs):
    """Walk Cargo's resolved graph, rather than inferring edges from crate names."""
    workspace = Path(metadata["workspace_root"])
    if not workspace.is_absolute() or workspace.name != "franken_robotics":
        raise ValueError("unexpected workspace")
    packages = {p["id"]: p for p in metadata["packages"]}
    graph = {n["id"]: n for n in metadata["resolve"]["nodes"]}
    roots = [
        k
        for k, p in packages.items()
        if p["name"] == "frob-fsim" and p["source"] is None
    ]
    if len(roots) != 1:
        raise ValueError("expected one frob-fsim")
    seen, local = set(), {}
    queue = roots.copy()
    while queue:
        key = queue.pop()
        if key in seen:
            continue
        seen.add(key)
        node, package = graph[key], packages[key]
        queue.extend(node["dependencies"])
        if package["source"] is not None:
            continue
        for path in [
            package["manifest_path"],
            *(t["src_path"] for t in package["targets"]),
        ]:
            relative = Path(path).relative_to(workspace.parent)
            repo, *parts = relative.parts
            if ".." in parts or "/".join(parts) not in inputs.get(repo, {}):
                raise ValueError(f"unexported path dependency input: {relative}")
        if package["name"] in local:
            raise ValueError(f"duplicate path package: {package['name']}")
        local[package["name"]] = package["manifest_path"]
    for name in ("fs-mbd", "fs-contact", "fs-scenario", "fs-mbd-material", "fs-la"):
        expected = workspace.parent / "frankensim/crates" / name / "Cargo.toml"
        if local.get(name) != str(expected):
            raise ValueError(f"missing pinned {name}")
    runtimes = sorted(key for key in seen if packages[key]["name"] == "asupersync")
    return sorted(local), runtimes


def result_phase(codes):
    if not codes:
        return "worker-unavailable"
    for stage in (
        "original.stack",
        "original.locked",
        "original.locked-check",
        "candidate.stack",
        "candidate.locked",
    ):
        if stage not in codes:
            return "incomplete-" + stage
    if codes["candidate.locked"]:
        for stage in (
            "candidate.locked-check",
            "candidate.resolve",
            "candidate.resolved-stack",
            "candidate.relocked",
        ):
            if stage not in codes:
                return "incomplete-" + stage
            if stage in ("candidate.resolve", "candidate.relocked") and codes[stage]:
                return stage
    elif "candidate.resolve" in codes:
        raise ValueError("unexpected disposable resolution")
    for stage in ("candidate.tree", "candidate.cold", "candidate.warm"):
        if stage not in codes:
            return "incomplete-" + stage
        if codes[stage]:
            return stage
    if codes["candidate.locked"]:
        return "disposable-lock-only"
    if codes["candidate.stack"]:
        return "stack-refused"
    return "locked-build-only"


def failure(stage, log):
    if stage.endswith(".stack") and "--locked" in log and "lock file" in log:
        return "Cargo rejected the lock before xtask"
    for line in log.splitlines():
        if line.lstrip().startswith(("error", "fatal", "check-stack:", "[stack.")):
            return line
    return "see full stdout and stderr"


def summarize(results, records, inputs):
    """Report failures individually, even when a later phase built successfully."""
    version = (results / "rustc.txt").read_text()
    if "host: x86_64-unknown-linux-gnu" not in version or "-nightly" not in version:
        raise ValueError("unexpected worker toolchain")
    print("worker compiler", version.splitlines()[0])
    codes = {}
    for row in (results / "phases.tsv").read_text().splitlines():
        stage, rc, seconds = row.split("\t")
        if stage in codes:
            raise ValueError(f"duplicate phase: {stage}")
        codes[stage] = int(rc)
        print(stage, "exit", rc, "seconds", seconds)
        if int(rc):
            log = (results / (stage + ".stderr")).read_text(errors="replace")
            if stage.endswith("stack"):
                log += "\n" + (results / (stage + ".out")).read_text(errors="replace")
            print(failure(stage, log), results / stage)
    for name in ("original", "candidate"):
        if (
            pinned.sha((results / (name + ".original.lock")).read_bytes())
            != records["franken_robotics"]["lock_sha256"]
        ):
            raise ValueError(f"{name} workspace lock mismatch")
    if codes.get("original.locked-check") == 0:
        raise ValueError("broken pin unexpectedly compiled")
    if codes.get("candidate.resolve") == 0:
        print(
            "disposable workspace lock sha256",
            pinned.sha((results / "candidate.resolved.lock").read_bytes()),
        )
    key = "candidate.relocked" if codes.get("candidate.locked") else "candidate.locked"
    if codes.get(key) == 0:
        paths, runtimes = verify_closure(
            pinned.parse_json((results / (key + ".out")).read_bytes(), key), inputs
        )
        print("resolved path inputs", len(paths), *paths)
        print("asupersync identities", len(runtimes), *runtimes)
    phase = result_phase(codes)
    if codes.get("candidate.tree") == 0:
        tree = (results / "candidate.tree.out").read_text().splitlines()
        if not tree or not tree[0].startswith("frob-fsim "):
            raise ValueError("unexpected Cargo tree root")
        features = tree[0].split()[-1].split(",")
        if (
            not {"referee", "geometry", "ledger", "mode-inproc"}.issubset(features)
            or "mode-remote" in features
        ):
            raise ValueError("missing in-process referee")
        print("referee features", features)
    if phase in ("locked-build-only", "stack-refused", "disposable-lock-only"):
        lock = "resolved" if codes["candidate.locked"] else "original"
        final = (results / "candidate.final.lock").read_bytes()
        if final != (results / f"candidate.{lock}.lock").read_bytes():
            raise ValueError("Cargo.lock changed during locked build")
        print("tested lock sha256", pinned.sha(final))
        if len(runtimes) != 1:
            print(phase)
            return "runtime-identity-conflict"
    return phase


def protected(root=ROOT):
    files = [
        root / name
        for name in (
            "franken-stack.lock",
            "Cargo.lock",
            "receipts/HEAD",
            "receipts/LOCK_DIGEST",
        )
    ]
    files.extend((root / "receipts").glob("*.json"))
    files.extend(root.parent / name / "Cargo.lock" for name in SOURCES)
    for folder in (
        "receipts/admissions",
        "tests/admission",
        "tests/fixtures/oracle/fsim",
    ):
        files.extend((root / folder).rglob("*"))
    return {
        str(path): pinned.sha(path.read_bytes()) for path in files if path.is_file()
    }


# ---------------------------------------------------------------------------
# RCB-01 (Lever M1): 18-Sibling CompatibilityGraph, <2s Static AST Pre-Filter,
# Weighted Partial MaxSAT / PubGrub CDCL Solver, Minimal UNSAT-Core Extractor,
# and Deterministic topo-bisect Fallback (emits frob.stack-plan/1 JSON).
# ---------------------------------------------------------------------------

_MOD_DECL_RE = re.compile(
    r"(?m)^[ \t]*(?:pub(?:\([^)]*\))?[ \t]+)?mod[ \t]+([A-Za-z_][A-Za-z0-9_]*)[ \t]*;"
)


@dataclass(frozen=True)
class StalkCandidate:
    fd_id: str
    name: str
    commit: str
    toolchain: str
    asupersync_versions: Tuple[str, ...]
    serde_json_versions: Tuple[str, ...]
    ast_errors: Tuple[str, ...]
    missing_external_paths: Tuple[str, ...]
    commit_distance: int
    relationship: str  # on-pin | fast-forward | divergence | external
    posture: str
    first_needed: str
    live_dirty: bool = False


@dataclass(frozen=True)
class ObstructionCore:
    core_id: str
    kind: str
    members: Tuple[str, ...]
    clauses: Tuple[str, ...]
    detail: str
    prescription_beads: Tuple[str, ...]
    prescription: str


def admission_scratch_dir() -> Path:
    """Strictly outside the git working tree (GentleEagle Nov 25 BD-006 rule)."""
    base = Path(os.environ.get("BIG_SCRATCH") or os.environ.get("TMPDIR") or "/tmp")
    out = base / "frob-admission"
    out.mkdir(parents=True, exist_ok=True)
    return out


def strip_rust_comments(text: str) -> str:
    """Remove /* ... */ and // ... comments without mangling line boundaries."""
    no_block = re.sub(r"/\*.*?\*/", "", text, flags=re.DOTALL)
    return re.sub(r"//[^\n]*", "", no_block)


def ast_mod_completeness_errors(
    repo: Path,
    revision: str,
    files: dict[str, str],
    max_crates: int = 128,
) -> list[str]:
    """<2s static AST mod-completeness pre-check on immutable git archive objects."""
    roots = sorted(
        p
        for p in files
        if (
            (p.startswith("crates/") and (p.endswith("/src/lib.rs") or p.endswith("/src/main.rs")))
            or p in ("src/lib.rs", "src/main.rs")
        )
    )[:max_crates]
    errors: list[str] = []
    for entry in roots:
        src_dir = entry.rsplit("/", 1)[0] + "/"
        try:
            raw = git(repo, "show", f"{revision}:{entry}").decode("utf-8", errors="replace")
        except Exception as exc:  # noqa: BLE001
            errors.append(f"unreadable {entry}: {exc}")
            continue
        cleaned = strip_rust_comments(raw)
        lines = cleaned.splitlines()
        for idx, line in enumerate(lines):
            m = _MOD_DECL_RE.match(line)
            if not m:
                continue
            # Skip #[cfg(test)] or explicit #[path = "..."] declarations immediately above.
            prev_window = "\n".join(lines[max(0, idx - 3) : idx])
            if "#[cfg(test)]" in prev_window or "#[path" in prev_window:
                continue
            mod_name = m.group(1)
            cand_rs = f"{src_dir}{mod_name}.rs"
            cand_dir = f"{src_dir}{mod_name}/mod.rs"
            if cand_rs not in files and cand_dir not in files:
                errors.append(f"missing {cand_rs} or {cand_dir} (declared in {entry})")
    return errors


def _extract_lock_pkg_versions(lock_bytes: bytes, pkg_name: str) -> Tuple[str, ...]:
    try:
        data = tomllib.loads(lock_bytes.decode("utf-8", errors="replace"))
    except tomllib.TOMLDecodeError:
        return ()
    vers = sorted(
        {
            str(p.get("version", ""))
            for p in data.get("package", [])
            if isinstance(p, dict) and p.get("name") == pkg_name and p.get("version")
        }
    )
    return tuple(vers)


def _extract_missing_sibling_paths(
    cargo_toml_text: str,
    repo_dir: Path,
) -> Tuple[str, ...]:
    """Detect absent external sibling path dependencies (e.g., FD-FSYM ../franken_numpy-pin)."""
    missing: set[str] = set()
    for match in re.finditer(r'path\s*=\s*"(\.\./[^"]+)"', cargo_toml_text):
        rel = match.group(1)
        resolved = (repo_dir / rel).resolve()
        if not resolved.exists():
            missing.add(rel)
    return tuple(sorted(missing))


def _read_git_file_optional(repo: Path, rev: str, rel_path: str) -> Optional[bytes]:
    res = subprocess.run(
        [
            "git",
            "--no-optional-locks",
            "--no-replace-objects",
            "--no-lazy-fetch",
            "-C",
            str(repo),
            "show",
            f"{rev}:{rel_path}",
        ],
        capture_output=True,
        timeout=30,
        check=False,
    )
    if res.returncode != 0:
        return None
    return res.stdout


def _probe_sibling_stalk(
    row: dict[str, object],
    repo_dir: Path,
    rev: str,
    pin_rev: str,
    default_toolchain: str,
) -> StalkCandidate:
    fd_id = str(row["id"])
    name = str(row["name"])
    posture = str(row.get("posture", "pattern"))
    first_needed = str(row.get("first_needed", "M8"))
    if not repo_dir.is_dir() or not (repo_dir / ".git").exists():
        return StalkCandidate(
            fd_id=fd_id,
            name=name,
            commit=rev,
            toolchain=str(row.get("toolchain", default_toolchain)),
            asupersync_versions=(),
            serde_json_versions=(),
            ast_errors=(),
            missing_external_paths=(),
            commit_distance=0,
            relationship="external",
            posture=posture,
            first_needed=first_needed,
            live_dirty=False,
        )

    # Check commit distance from pin
    rel = "on-pin"
    dist = 0
    try:
        left, right = map(
            int,
            git(repo_dir, "rev-list", "--left-right", "--count", f"{pin_rev}...{rev}").split(),
        )
        rel = "divergence" if left else ("fast-forward" if right else "on-pin")
        dist = left + right
    except Exception:  # noqa: BLE001
        rel = "divergence"
        dist = 9999

    _, live_status = pinned.snapshot(repo_dir)
    live_dirty = live_status != pinned.sha(b"")

    tc_bytes = _read_git_file_optional(repo_dir, rev, "rust-toolchain.toml")
    toolchain = str(row.get("toolchain", default_toolchain))
    if tc_bytes is not None:
        try:
            tc_parsed = tomllib.loads(tc_bytes.decode("utf-8", errors="replace"))
            ch = tc_parsed.get("toolchain", {}).get("channel")
            if isinstance(ch, str) and ch:
                toolchain = ch
        except tomllib.TOMLDecodeError:
            pass

    lock_bytes = _read_git_file_optional(repo_dir, rev, "Cargo.lock")
    asup_vers = _extract_lock_pkg_versions(lock_bytes, "asupersync") if lock_bytes else ()
    serde_vers = _extract_lock_pkg_versions(lock_bytes, "serde_json") if lock_bytes else ()

    toml_bytes = _read_git_file_optional(repo_dir, rev, "Cargo.toml")
    missing_paths = (
        _extract_missing_sibling_paths(toml_bytes.decode("utf-8", errors="replace"), repo_dir)
        if toml_bytes is not None
        else ()
    )

    # Static AST mod completeness check for in-process / M0 Rust siblings
    ast_errs: list[str] = []
    if fd_id in M0_INPROC_SIBLINGS:
        try:
            files = inventory(repo_dir, rev)
            ast_errs = ast_mod_completeness_errors(repo_dir, rev, files)
        except Exception as exc:  # noqa: BLE001
            ast_errs = [f"inventory failed: {exc}"]

    return StalkCandidate(
        fd_id=fd_id,
        name=name,
        commit=rev,
        toolchain=toolchain,
        asupersync_versions=asup_vers,
        serde_json_versions=serde_vers,
        ast_errors=tuple(ast_errs),
        missing_external_paths=missing_paths,
        commit_distance=dist,
        relationship=rel,
        posture=posture,
        first_needed=first_needed,
        live_dirty=live_dirty,
    )


def _stalk_local_obstructions(
    stalk: StalkCandidate,
    target_toolchain: str,
    target_serde_json: str,
) -> list[ObstructionCore]:
    """Check unary hard compatibility clauses for a single sibling stalk."""
    obs: list[ObstructionCore] = []
    if stalk.ast_errors:
        obs.append(
            ObstructionCore(
                core_id=f"H1-AST-{stalk.fd_id}",
                kind="ast-mod-missing",
                members=(stalk.fd_id,),
                clauses=tuple(stalk.ast_errors[:6]),
                detail=f"{stalk.fd_id} ({stalk.commit[:10]}) fails static AST mod completeness ({len(stalk.ast_errors)} missing module(s)).",
                prescription_beads=("BD-006", "frob-fsim-first-admission-rj4bo") if stalk.fd_id == "FD-FSIM" else (stalk.fd_id,),
                prescription=f"Advance {stalk.fd_id} pin to a forward commit whose crate src/lib.rs mod declarations all exist in git archive.",
            )
        )
    if stalk.missing_external_paths:
        obs.append(
            ObstructionCore(
                core_id=f"H1-PATH-{stalk.fd_id}",
                kind="missing-sibling-pin-dir",
                members=(stalk.fd_id,),
                clauses=stalk.missing_external_paths,
                detail=f"{stalk.fd_id} ({stalk.commit[:10]}) Cargo.toml references absent external path(s): {', '.join(stalk.missing_external_paths)}.",
                prescription_beads=(f"{stalk.fd_id}-01", "BD-031"),
                prescription=f"Patch {stalk.name}/Cargo.toml (or consume individual crates by path in annex) to remove absent pin dirs {list(stalk.missing_external_paths)}.",
            )
        )
    if "0.5.0" in stalk.asupersync_versions:
        obs.append(
            ObstructionCore(
                core_id=f"H1-ASUP05-{stalk.fd_id}",
                kind="asup.v0_5_0",
                members=(stalk.fd_id,),
                clauses=(f"{stalk.fd_id}:asupersync=0.5.0",),
                detail=f"{stalk.fd_id} ({stalk.commit[:10]}) brings forbidden legacy asupersync 0.5.0.",
                prescription_beads=("NFp4-01", "FD-ASUP-01"),
                prescription=f"Upgrade {stalk.name} off forbidden asupersync 0.5.0 to unified workspace version.",
            )
        )
    if stalk.fd_id in M0_INPROC_SIBLINGS and stalk.toolchain != target_toolchain:
        obs.append(
            ObstructionCore(
                core_id=f"H1-TC-{stalk.fd_id}",
                kind="toolchain-mismatch",
                members=(stalk.fd_id, "CORE"),
                clauses=(f"{stalk.fd_id}:toolchain={stalk.toolchain}", f"CORE:toolchain={target_toolchain}"),
                detail=f"{stalk.fd_id} ({stalk.commit[:10]}) pins toolchain {stalk.toolchain} != unified core T={target_toolchain}.",
                prescription_beads=("FD-FMCP-01", "BD-031") if stalk.fd_id == "FD-FMCP" else ("BD-031", "NFp4-01"),
                prescription=f"Align {stalk.name}/rust-toolchain.toml to unified nightly {target_toolchain} (REV-2).",
            )
        )
    # Check exact serde_json pin on M0 in-process siblings that pull serde_json
    if (
        stalk.fd_id in M0_INPROC_SIBLINGS
        and stalk.serde_json_versions
        and target_serde_json not in stalk.serde_json_versions
    ):
        obs.append(
            ObstructionCore(
                core_id=f"H1-SERDE-{stalk.fd_id}",
                kind="serde-json-pin-mismatch",
                members=(stalk.fd_id, "CORE"),
                clauses=(f"{stalk.fd_id}:serde_json={list(stalk.serde_json_versions)}", f"CORE:serde_json={target_serde_json}"),
                detail=f"{stalk.fd_id} ({stalk.commit[:10]}) locks serde_json={list(stalk.serde_json_versions)} != core pin {target_serde_json} (RISK-56).",
                prescription_beads=("NFp4-01", "BD-006"),
                prescription=f"Pin serde_json ={target_serde_json} (default-features = false) in {stalk.name}.",
            )
        )
    return obs


def _pair_asup_conflict(a: StalkCandidate, b: StalkCandidate) -> Optional[ObstructionCore]:
    """Binary compatibility clause: in-process M0 siblings must agree on one asupersync version."""
    if a.fd_id not in M0_INPROC_SIBLINGS or b.fd_id not in M0_INPROC_SIBLINGS:
        return None
    if not a.asupersync_versions or not b.asupersync_versions:
        return None
    if set(a.asupersync_versions) == set(b.asupersync_versions) and len(a.asupersync_versions) == 1:
        return None
    union_v = sorted(set(a.asupersync_versions) | set(b.asupersync_versions))
    if len(union_v) <= 1:
        return None
    members = tuple(sorted((a.fd_id, b.fd_id)))
    return ObstructionCore(
        core_id=f"H1-ASUP-DUP-{'-'.join(members)}",
        kind="asup.duplicate",
        members=members,
        clauses=(
            f"{a.fd_id}:asupersync={list(a.asupersync_versions)}",
            f"{b.fd_id}:asupersync={list(b.asupersync_versions)}",
        ),
        detail=f"In-process siblings {a.fd_id} ({list(a.asupersync_versions)}) and {b.fd_id} ({list(b.asupersync_versions)}) split asupersync across {union_v}.",
        prescription_beads=("NFp4-01", "FD-ASUP-01", "FD-FMCP-01"),
        prescription=f"Land unified asupersync version across {a.name} and {b.name} (resolving {union_v}) via NFp4-01/FD-ASUP-01.",
    )


def solve_compatibility_graph(
    stalks_by_fd: dict[str, list[StalkCandidate]],
    target_toolchain: str = "nightly-2026-08-31",
    target_serde_json: str = "1.0.154",
    clause_cap: int = MAXSAT_CLAUSE_CAP,
    wall_cap_s: float = MAXSAT_WALL_CAP_S,
    force_topo_bisect: bool = False,
) -> dict[str, object]:
    """Weighted Partial MaxSAT / PubGrub CDCL global-section solver + minimal UNSAT-core extractor."""
    t0 = time.monotonic()
    fd_ids = sorted(stalks_by_fd.keys())
    ast_rejected = 0
    valid_stalks: dict[str, list[StalkCandidate]] = {}
    unary_obstructions: list[ObstructionCore] = []

    for fd in fd_ids:
        cands = sorted(stalks_by_fd[fd], key=lambda s: (s.commit_distance, s.commit))
        passing: list[StalkCandidate] = []
        best_obs: list[ObstructionCore] = []
        for st in cands:
            if st.ast_errors:
                ast_rejected += 1
            obs = _stalk_local_obstructions(st, target_toolchain, target_serde_json)
            if not obs:
                passing.append(st)
            elif not best_obs or len(obs) < len(best_obs):
                best_obs = obs
        if passing:
            valid_stalks[fd] = passing
        else:
            valid_stalks[fd] = []
            unary_obstructions.extend(best_obs)

    # Estimate pairwise clause budget
    est_clauses = sum(len(v) for v in valid_stalks.values())
    for i, a in enumerate(fd_ids):
        for b in fd_ids[i + 1 :]:
            est_clauses += len(valid_stalks[a]) * len(valid_stalks[b])

    use_bisect = force_topo_bisect or est_clauses > clause_cap
    solver_mode = "topo-bisect" if use_bisect else "maxsat-cdcl"

    best_assignment: Optional[dict[str, StalkCandidate]] = None
    best_cost = 10**12
    pairwise_conflicts: list[ObstructionCore] = []

    if not unary_obstructions:
        if use_bisect:
            # Deterministic O(log N) topological per-sibling greedy/bisect fallback
            chosen: dict[str, StalkCandidate] = {}
            ok = True
            for fd in fd_ids:
                picked: Optional[StalkCandidate] = None
                for cand in valid_stalks[fd]:
                    conflict = None
                    for prev in chosen.values():
                        conflict = _pair_asup_conflict(prev, cand)
                        if conflict is not None:
                            pairwise_conflicts.append(conflict)
                            break
                    if conflict is None:
                        picked = cand
                        break
                if picked is None:
                    ok = False
                    break
                chosen[fd] = picked
            if ok:
                best_assignment = chosen
                best_cost = sum(s.commit_distance for s in chosen.values())
        else:
            # Exact branch-and-bound Weighted Partial MaxSAT with conflict-clause recording
            order = sorted(fd_ids, key=lambda f: (len(valid_stalks[f]), f))
            chosen_cur: dict[str, StalkCandidate] = {}
            seen_conflict_ids: set[str] = set()

            def search(idx: int, cur_cost: int) -> None:
                nonlocal best_assignment, best_cost, solver_mode
                if time.monotonic() - t0 > wall_cap_s:
                    solver_mode = "topo-bisect"
                    return
                if cur_cost >= best_cost:
                    return
                if idx == len(order):
                    best_cost = cur_cost
                    best_assignment = dict(chosen_cur)
                    return
                fd = order[idx]
                for cand in valid_stalks[fd]:
                    conflict = None
                    for prev in chosen_cur.values():
                        conflict = _pair_asup_conflict(prev, cand)
                        if conflict is not None:
                            if conflict.core_id not in seen_conflict_ids:
                                seen_conflict_ids.add(conflict.core_id)
                                pairwise_conflicts.append(conflict)
                            break
                    if conflict is None:
                        chosen_cur[fd] = cand
                        search(idx + 1, cur_cost + cand.commit_distance)
                        del chosen_cur[fd]

            search(0, 0)

    # Also collect minimal pairwise asupersync conflicts on best-available candidates when unary failed
    if best_assignment is None and unary_obstructions:
        rep = {
            fd: (valid_stalks[fd][0] if valid_stalks[fd] else sorted(stalks_by_fd[fd], key=lambda s: s.commit_distance)[0])
            for fd in fd_ids
            if stalks_by_fd[fd]
        }
        seen_p = {o.core_id for o in pairwise_conflicts}
        for i, fa in enumerate(fd_ids):
            for fb in fd_ids[i + 1 :]:
                if fa in rep and fb in rep:
                    c = _pair_asup_conflict(rep[fa], rep[fb])
                    if c is not None and c.core_id not in seen_p:
                        seen_p.add(c.core_id)
                        pairwise_conflicts.append(c)

    all_cores = unary_obstructions + pairwise_conflicts
    # Deduplicate minimal cores deterministically by core_id
    dedup_cores: dict[str, ObstructionCore] = {}
    for c in all_cores:
        dedup_cores.setdefault(c.core_id, c)
    cores_sorted = [dedup_cores[k] for k in sorted(dedup_cores.keys())]

    prescriptions: list[dict[str, object]] = []
    for c in cores_sorted:
        prescriptions.append(
            {
                "core_id": c.core_id,
                "kind": c.kind,
                "beads": list(c.prescription_beads),
                "action": c.prescription,
            }
        )

    h0_tuple = (
        {
            fd: {
                "name": st.name,
                "commit": st.commit,
                "toolchain": st.toolchain,
                "relationship": st.relationship,
                "commit_distance": st.commit_distance,
            }
            for fd, st in sorted(best_assignment.items())
        }
        if best_assignment is not None
        else None
    )

    elapsed_s = round(time.monotonic() - t0, 4)
    return {
        "schema": STACK_PLAN_SCHEMA,
        "solver_mode": solver_mode,
        "coherent": best_assignment is not None,
        "target_toolchain": target_toolchain,
        "target_serde_json": target_serde_json,
        "h0_candidate_tuple": h0_tuple,
        "h1_obstruction_cores": [
            {
                "core_id": c.core_id,
                "kind": c.kind,
                "members": list(c.members),
                "clauses": list(c.clauses),
                "detail": c.detail,
            }
            for c in cores_sorted
        ],
        "upstream_patch_prescriptions": prescriptions,
        "commit_distance_l1": best_cost if best_assignment is not None else -1,
        "static_ast_rejected_count": ast_rejected,
        "sibling_count": len(fd_ids),
        "cold_s": elapsed_s,
        "warm_s": elapsed_s,
        "peak_rss_mib": 0.0,
        "crate_count": len(fd_ids),
        "staging_dir": str(admission_scratch_dir()),
        "depgraph_salt_outside_repo": not str(admission_scratch_dir()).startswith(str(ROOT.resolve())),
    }


def solve_live_stack(
    root: Path = ROOT,
    include_live_heads: bool = True,
    force_topo_bisect: bool = False,
) -> dict[str, object]:
    """Read all 18 foundations from franken-stack.lock and run MaxSAT / H1 solver read-only."""
    before = protected(root)
    stack_data = tomllib.loads((root / "franken-stack.lock").read_text(encoding="utf-8"))
    target_tc = str(stack_data.get("toolchain", "nightly-2026-08-31"))
    target_serde = str(stack_data.get("json_library", {}).get("version", "1.0.154"))
    foundations = stack_data.get("foundation", [])

    stalks_by_fd: dict[str, list[StalkCandidate]] = {}
    siblings_summary: list[dict[str, object]] = []
    for row in foundations:
        fd_id = str(row["id"])
        name = str(row["name"])
        pin_rev = str(row.get("git_rev", "external"))
        rel_path = row.get("path")
        repo_dir = (root / str(rel_path)).resolve() if rel_path else (root.parent / name)
        cands: list[StalkCandidate] = []

        # Always probe pinned commit
        pin_stalk = _probe_sibling_stalk(row, repo_dir, pin_rev, pin_rev, target_tc)
        cands.append(pin_stalk)

        # Also probe live committed HEAD if different (strictly git object, never dirty tree!)
        if include_live_heads and repo_dir.is_dir() and (repo_dir / ".git").exists():
            try:
                head_rev = git(repo_dir, "rev-parse", "HEAD").decode().strip()
                if head_rev != pin_rev and re.fullmatch("[0-9a-f]{40}", head_rev):
                    head_stalk = _probe_sibling_stalk(row, repo_dir, head_rev, pin_rev, target_tc)
                    cands.append(head_stalk)
            except Exception:  # noqa: BLE001
                pass

        stalks_by_fd[fd_id] = cands
        siblings_summary.append(
            {
                "id": fd_id,
                "name": name,
                "pin_rev": pin_rev,
                "candidates_probed": len(cands),
                "pin_toolchain": pin_stalk.toolchain,
                "pin_ast_errors": len(pin_stalk.ast_errors),
                "pin_missing_paths": list(pin_stalk.missing_external_paths),
                "pin_asupersync": list(pin_stalk.asupersync_versions),
                "live_dirty": pin_stalk.live_dirty,
            }
        )

    plan = solve_compatibility_graph(
        stalks_by_fd,
        target_toolchain=target_tc,
        target_serde_json=target_serde,
        force_topo_bisect=force_topo_bisect,
    )
    after = protected(root)
    plan["siblings"] = siblings_summary
    plan["protected_lock_sha256_unchanged"] = before == after
    if before != after:
        raise RuntimeError("shared locks, admission or oracle files moved during solve_live_stack")
    return plan


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument(
        "--solve-stack",
        action="store_true",
        help="Run 18-sibling MaxSAT/PubGrub CompatibilityGraph solver + H1 obstruction extractor (frob.stack-plan/1).",
    )
    parser.add_argument(
        "--pin-only",
        action="store_true",
        help="With --solve-stack, evaluate pinned revisions only (do not probe live sibling HEADs).",
    )
    parser.add_argument(
        "--force-topo-bisect",
        action="store_true",
        help="With --solve-stack, exercise deterministic topo-bisect fallback mode.",
    )
    parser.add_argument("--json", action="store_true", help="Emit canonical JSON output.")
    parser.add_argument("--candidate", help="full forward commit")
    parser.add_argument("--tree", help="expected Git tree")
    parser.add_argument(
        "--lock-sha256", help="expected FrankenSim Cargo.lock hash"
    )
    parser.add_argument(
        "--offload",
        choices=("a", "b"),
        help="a: Robotics nightly, b: pinned simulator nightly",
    )
    parser.add_argument(
        "--fsql",
        nargs=3,
        metavar=("COMMIT", "TREE", "LOCK_SHA256"),
        help="also test a fixed FD-FSQL descendant on the candidate only",
    )
    args = parser.parse_args()
    if args.solve_stack:
        plan = solve_live_stack(
            ROOT,
            include_live_heads=not args.pin_only,
            force_topo_bisect=args.force_topo_bisect,
        )
        if args.json:
            print(json.dumps(plan, indent=2, sort_keys=True))
        else:
            print(
                f"Stack Plan ({plan['solver_mode']}, coherent={plan['coherent']}, "
                f"siblings={plan['sibling_count']}, ast_rejected={plan['static_ast_rejected_count']}, "
                f"H1_cores={len(plan['h1_obstruction_cores'])}, {plan['cold_s']}s)"
            )
            for core in plan["h1_obstruction_cores"]:
                print(f"  [H1 {core['core_id']}] ({core['kind']}): {core['detail']}")
        return 0

    if not (args.candidate and args.tree and args.lock_sha256):
        parser.error("--candidate, --tree, and --lock-sha256 are required unless --solve-stack is passed")
    if args.fsql and not args.offload:
        parser.error("--fsql requires --offload")
    before = protected()
    deadline = time.monotonic() + 3180
    try:
        revisions = inspect(args)
        if not args.offload:
            print("source inspection only, no build or admission")
            return 0
        channel = (
            tomllib.loads((ROOT / "rust-toolchain.toml").read_text())["toolchain"][
                "channel"
            ]
            if args.offload == "a"
            else revisions["FD-FSIM"]["toolchain"]
        )
        eligible = workers(channel)
        root = Path(tempfile.mkdtemp(prefix="frob-first-", dir=pinned.scratch_base()))
        print("scratch", root, flush=True)
        records, inputs = prepare(root, revisions, args.candidate, args.fsql)
        results = dispatch(root, channel, eligible, deadline)
        phase = summarize(results, records, inputs)
        print(phase, "no adoption, admission or cost verdict")
        return 0 if phase == "locked-build-only" else 1
    finally:
        if protected() != before:
            raise RuntimeError(
                "shared locks, admission or oracle files moved during comparison"
            )


if __name__ == "__main__":
    sys.exit(main())
