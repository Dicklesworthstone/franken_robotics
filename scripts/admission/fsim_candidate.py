"""Before BD-006, compare a named FrankenSim commit to the broken first pin.

Run via fsim_candidate.sh. A successful build here is a compatibility
observation only. The owner still controls the lock and admission records.
"""

import argparse
import bisect
import gzip
import hashlib
import io
import json
import os
import re
import subprocess
import sys
import tarfile
import tempfile
import time
import tomllib
from concurrent.futures import ThreadPoolExecutor
from dataclasses import dataclass
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT))
from tools.oracle import fsim_g1_reference as pinned

STACK_PLAN_SCHEMA = "frob.stack-plan/1"
MAXSAT_CLAUSE_CAP = 50_000
MAXSAT_WALL_CAP_S = 10.0
M0_INPROC_SIBLINGS = frozenset({"FD-FSIM", "FD-ASUP", "FD-FSQL", "FD-FT", "FD-FNP", "FD-FSCI", "FD-FSYM", "FD-FMCP"})
IN_PROCESS = M0_INPROC_SIBLINGS | {"CORE"}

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
    (root / "scripts/lib").mkdir(parents=True, exist_ok=True)
    (root / "scripts/lib/envelope.sh").write_bytes(pinned.ENVELOPE.read_bytes())
    (root / "scripts/lib/envelope_guard.py").write_bytes(
        pinned.ENVELOPE_GUARD.read_bytes()
    )
    (root / "envelope.sh").write_bytes(pinned.ENVELOPE.read_bytes())
    hashes = []
    for path in sorted(p for p in root.rglob("*") if p.is_file()):
        rel = path.relative_to(root).as_posix()
        with path.open("rb") as stream:
            hashes.append(
                f"{hashlib.file_digest(stream, 'sha256').hexdigest()}  {rel}\n"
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
        if "candidate.locked-check" in codes and "candidate.resolve" not in codes:
            return "candidate.locked"
        # Older diagnostic runs also recorded a disposable resolution.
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

# A lexical preflight, not expansion of macros or evaluation of feature expressions.
# Consume literals before looking for braces or declarations in their contents.
_RUST_ITEM = re.compile(
    r'//[^\n]*|/\*|\b(?:b|c)?r(?P<hashes>#{0,255})".*?"(?P=hashes)'
    r'|"(?:[^"\\]|\\.)*"|\'(?:[^\'\\]|\\(?:x[0-9a-fA-F]{2}|u\{[0-9a-fA-F_]+\}|.))\''
    r'|(?P<attr_open>#\s*(?:!\s*)?\[)'
    r'|\bmod\s+(?:r#)?(?P<name>[^\W\d]\w*)\s*(?P<body>[;{])|[{};]',
    re.DOTALL,
)
_RUST_ATTR_TOKEN = re.compile(
    r'//[^\n]*|/\*|\b(?:b|c)?r(?P<hashes>#{0,255})".*?"(?P=hashes)'
    r'|"(?:[^"\\]|\\.)*"|\'(?:[^\'\\]|\\(?:x[0-9a-fA-F]{2}|u\{[0-9a-fA-F_]+\}|.))\''
    r'|[\[\]]',
    re.DOTALL,
)
_BLOCK_COMMENT = re.compile(r"/\*|\*/")


@dataclass(frozen=True)
class StalkCandidate:
    fd_id: str
    name: str
    commit: str
    toolchain: str
    asupersync_versions: tuple[str, ...]
    serde_json_versions: tuple[str, ...]
    ast_errors: tuple[str, ...]
    missing_external_paths: tuple[str, ...]
    commit_distance: int
    relationship: str  # on-pin | fast-forward | divergence | external
    posture: str
    first_needed: str
    live_dirty: bool = False
    scan_s: float = 0.0


@dataclass(frozen=True)
class ObstructionCore:
    core_id: str
    kind: str
    members: tuple[str, ...]
    clauses: tuple[str, ...]
    detail: str
    prescription_beads: tuple[str, ...]
    prescription: str


def admission_scratch_dir() -> Path:
    """Strictly outside the git working tree (GentleEagle Nov 25 BD-006 rule)."""
    base = Path(os.environ.get("BIG_SCRATCH") or os.environ.get("TMPDIR") or "/tmp")
    out = (base / "frob-admission").resolve()
    if out.is_relative_to(ROOT) or any((p / ".git").exists() for p in (out, *out.parents)):
        raise ValueError("admission scratch must be outside project checkouts")
    out.mkdir(parents=True, exist_ok=True)
    return out


def _module_layouts(text: str, src_dir: str):
    """Yield possible filenames for each file-backed module in a Rust root."""
    directories = [src_dir]
    pos = 0
    path = None
    test_only = False
    last_mod = max((m.start() for m in re.finditer(r"mod\s+(?:r#)?\w+\s*;", text)), default=-1)
    while pos <= last_mod and (match := _RUST_ITEM.search(text, pos)):
        pos = match.end()
        token = match[0]
        if token == "/*":
            depth = 1
            while depth:
                comment = _BLOCK_COMMENT.search(text, pos)
                if not comment:
                    raise ValueError("unterminated Rust block comment")
                pos = comment.end()
                depth += 1 if comment[0] == "/*" else -1
            continue
        if match["attr_open"] is not None:
            inner_attr = "!" in match["attr_open"]
            attr_start = pos
            depth = 1
            while depth:
                at = _RUST_ATTR_TOKEN.search(text, pos)
                if not at:
                    raise ValueError("unterminated Rust attribute")
                pos = at.end()
                atok = at[0]
                if atok == "/*":
                    cdepth = 1
                    while cdepth:
                        comment = _BLOCK_COMMENT.search(text, pos)
                        if not comment:
                            raise ValueError("unterminated Rust block comment")
                        pos = comment.end()
                        cdepth += 1 if comment[0] == "/*" else -1
                elif atok == "[":
                    depth += 1
                elif atok == "]":
                    depth -= 1
            if not inner_attr:
                attr = text[attr_start : pos - 1].strip()
                if re.fullmatch(r"cfg\s*\(\s*test\s*\)", attr):
                    test_only = True
                elif explicit := re.fullmatch(r'path\s*=\s*"([^"]+)"', attr):
                    path = explicit[1]
            continue
        parent = directories[-1]
        if name := match["name"]:
            base = None if parent is None or test_only else parent + (path or name)
            if match["body"] == "{":
                directories.append(base + "/" if base else None)
            elif base is not None:
                if path:
                    yield (os.path.normpath(base),)
                else:
                    yield (base + ".rs", base + "/mod.rs")
        elif token == "{":
            # A function, impl, macro body, etc. is not an inline module.
            directories.append(None)
        elif token == "}" and len(directories) > 1:
            directories.pop()
        elif token != ";":
            continue
        path = None
        test_only = False


def _root_sources(repo, files, roots):
    """Read the exact blobs from ls-tree with one Git process per revision."""
    # Git writes each blob before reading the next request. A blocking
    # write to its stdin pipe can stall communicate() past its timeout
    # when stdout also fills. Give Git a seekable request and drain stdout.
    with tempfile.TemporaryFile(dir=admission_scratch_dir()) as request:
        for path in roots:
            request.write((files[path] + "\n").encode("ascii"))
        request.seek(0)
        data = subprocess.check_output(
            [
                "git",
                "--no-optional-locks",
                "--no-replace-objects",
                "--no-lazy-fetch",
                "-C",
                repo,
                "cat-file",
                "--batch",
            ],
            stdin=request,
            timeout=30,
        )
    stream = io.BytesIO(data)
    for path in roots:
        oid, kind, size = stream.readline().split()
        if oid.decode() != files[path] or kind != b"blob":
            raise ValueError(f"unexpected Git object for {path}")
        raw = stream.read(int(size))
        if len(raw) != int(size) or stream.read(1) != b"\n":
            raise ValueError(f"incomplete Git object for {path}")
        yield path, raw.decode("utf-8")


def ast_mod_completeness_errors(
    repo: Path,
    revision: str,
    files: dict[str, str],
) -> list[str]:
    """Scan every crate root in the immutable inventory, including late-sorted crates."""
    roots = sorted(
        p for p in files if re.fullmatch(r"(?:crates/[^/]+/)?src/(?:lib|main)\.rs", p)
    )
    errors: list[str] = []
    for entry, text in _root_sources(repo, files, roots):
        src_dir = entry.rsplit("/", 1)[0] + "/"
        for layouts in _module_layouts(text, src_dir):
            found = [path for path in layouts if path in files]
            if not found:
                errors.append(f"missing {' or '.join(layouts)} (declared in {entry} at {revision})")
            elif len(found) > 1:
                errors.append(f"ambiguous {' and '.join(found)} (declared in {entry} at {revision})")
    return errors


def _lock_versions(lock, pkg_name: str) -> tuple[str, ...]:
    # Two package IDs at the same version but from different sources are
    # still two runtimes. Do not deduplicate version strings here.
    return tuple(sorted(pkg["version"] for pkg in lock["package"] if pkg["name"] == pkg_name))


def _extract_missing_sibling_paths(
    cargo_toml_text: str,
    repo_dir: Path,
    sibling_pins: dict[Path, str] | None = None,
) -> tuple[str, ...]:
    """Detect absent external sibling path dependencies (e.g., FD-FSYM ../franken_numpy-pin)."""
    missing: set[str] = set()
    resolved_repo = repo_dir.resolve()
    resolved_pins = {p.resolve(): rev for p, rev in (sibling_pins or {}).items()}
    tables = [tomllib.loads(cargo_toml_text)]
    while tables:
        table = tables.pop()
        tables.extend(v for v in table.values() if isinstance(v, dict))
        rel = table.get("path")
        if not isinstance(rel, str) or not rel.startswith("../"):
            continue
        target = (resolved_repo / rel).resolve()
        owner = next((p for p in resolved_pins if target.is_relative_to(p)), None)
        if owner is None or _read_git_file_optional(
            owner, resolved_pins[owner], str(target.relative_to(owner) / "Cargo.toml")
        ) is None:
            missing.add(rel)
    return tuple(sorted(missing))


def _read_git_file_optional(repo: Path, rev: str, rel_path: str) -> bytes | None:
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


def _scan_modules(source: tuple[Path, str]) -> tuple[tuple[str, ...], float]:
    # Exclude unrelated submodules (e.g. the SQLite reference checkout).
    repo, rev = source
    start = time.monotonic()
    files = inventory(repo, rev, ("crates", "src", "tests/conformance"))
    errors = ast_mod_completeness_errors(repo, rev, files)
    return tuple(errors), time.monotonic() - start


def _probe_sibling_stalk(
    row: dict[str, object],
    repo_dir: Path,
    rev: str,
    pin_rev: str,
    default_toolchain: str,
    scans: dict[tuple[Path, str], tuple[tuple[str, ...], float]],
    sibling_pins: dict[Path, str] | None = None,
) -> StalkCandidate:
    fd_id = str(row["id"])
    name = str(row["name"])
    posture = str(row.get("posture", "pattern"))
    first_needed = str(row.get("first_needed", "M8"))
    if rev == "external" or not (repo_dir / ".git").exists():
        # A registry package has no Git tree. A nested pattern (FD-FKER)
        # belongs to its containing repository; verify that tree at the pin.
        if rev != "external":
            parent = next((p for p in sibling_pins or () if p in repo_dir.parents), None)
            if parent is None or not git(
                parent, "ls-tree", "-d", rev, "--", str(repo_dir.relative_to(parent))
            ):
                raise ValueError(f"{fd_id}: cannot inspect pinned source at {repo_dir}")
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
    left, right = map(
        int,
        git(repo_dir, "rev-list", "--left-right", "--count", f"{pin_rev}...{rev}").split(),
    )
    rel = "divergence" if left else ("fast-forward" if right else "on-pin")
    dist = left + right

    _, live_status = pinned.snapshot(repo_dir)
    live_dirty = live_status != pinned.sha(b"")

    tc_bytes = _read_git_file_optional(repo_dir, rev, "rust-toolchain.toml")
    toolchain = str(row.get("toolchain", default_toolchain))
    if tc_bytes is not None:
        toolchain = tomllib.loads(tc_bytes.decode())["toolchain"]["channel"]

    lock_bytes = _read_git_file_optional(repo_dir, rev, "Cargo.lock")
    toml_bytes = _read_git_file_optional(repo_dir, rev, "Cargo.toml")
    if fd_id in IN_PROCESS and not (lock_bytes and toml_bytes):
        raise ValueError(f"{fd_id} at {rev}: missing Cargo.lock or Cargo.toml")
    lock = tomllib.loads(lock_bytes.decode()) if lock_bytes else {"package": []}
    asup_vers = _lock_versions(lock, "asupersync")
    serde_vers = _lock_versions(lock, "serde_json")
    missing_paths = (
        _extract_missing_sibling_paths(toml_bytes.decode(), repo_dir, sibling_pins)
        if toml_bytes is not None
        else ()
    )

    errors, elapsed = scans[repo_dir, rev] if fd_id in IN_PROCESS else ((), 0.0)
    return StalkCandidate(
        fd_id=fd_id,
        name=name,
        commit=rev,
        toolchain=toolchain,
        asupersync_versions=asup_vers,
        serde_json_versions=serde_vers,
        ast_errors=errors,
        missing_external_paths=missing_paths,
        commit_distance=dist,
        relationship=rel,
        posture=posture,
        first_needed=first_needed,
        live_dirty=live_dirty,
        scan_s=elapsed,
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
                clauses=stalk.ast_errors,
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
    if stalk.fd_id in IN_PROCESS and len(stalk.asupersync_versions) > 1:
        obs.append(ObstructionCore(
            f"H1-ASUP-DUP-{stalk.fd_id}", "asup.duplicate", (stalk.fd_id,),
            tuple(f"{stalk.fd_id}:asupersync={v}" for v in stalk.asupersync_versions),
            f"{stalk.fd_id} already resolves multiple asupersync packages.",
            ("NFp4-01", "FD-ASUP-01"),
            f"Unify the asupersync packages within {stalk.name}.",
        ))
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
    if stalk.fd_id in IN_PROCESS and stalk.toolchain != target_toolchain:
        obs.append(
            ObstructionCore(
                core_id=f"H1-TC-{stalk.fd_id}",
                kind="toolchain-mismatch",
                members=(stalk.fd_id, "CORE") if stalk.fd_id != "CORE" else ("CORE",),
                clauses=(f"{stalk.fd_id}:toolchain={stalk.toolchain}", f"CORE:toolchain={target_toolchain}"),
                detail=f"{stalk.fd_id} ({stalk.commit[:10]}) pins toolchain {stalk.toolchain} != unified core T={target_toolchain}.",
                prescription_beads=("FD-FMCP-01", "BD-031") if stalk.fd_id == "FD-FMCP" else ("BD-031", "NFp4-01"),
                prescription=f"Align {stalk.name}/rust-toolchain.toml to unified nightly {target_toolchain} (REV-2).",
            )
        )
    # Check exact serde_json pin on M0 in-process siblings that pull serde_json
    if (
        stalk.fd_id in IN_PROCESS
        and (stalk.serde_json_versions or stalk.fd_id == "CORE")
        and stalk.serde_json_versions != (target_serde_json,)
    ):
        obs.append(
            ObstructionCore(
                core_id=f"H1-SERDE-{stalk.fd_id}",
                kind="serde-json-pin-mismatch",
                members=(stalk.fd_id, "CORE") if stalk.fd_id != "CORE" else ("CORE",),
                clauses=(f"{stalk.fd_id}:serde_json={list(stalk.serde_json_versions)}", f"CORE:serde_json={target_serde_json}"),
                detail=f"{stalk.fd_id} ({stalk.commit[:10]}) locks serde_json={list(stalk.serde_json_versions)} != core pin {target_serde_json} (RISK-56).",
                prescription_beads=("NFp4-01", "BD-006"),
                prescription=f"Pin serde_json ={target_serde_json} (default-features = false) in {stalk.name}.",
            )
        )
    return obs


def _runtime(stalk: StalkCandidate) -> str:
    """Empty means this candidate imposes no shared runtime constraint."""
    if stalk.fd_id in IN_PROCESS and stalk.asupersync_versions:
        return stalk.asupersync_versions[0]
    return ""


def _runtime_obstruction(domains: dict[str, list[StalkCandidate]]) -> ObstructionCore | None:
    """Shrink an empty version intersection to an inclusion-minimal set of siblings.

    A conflict between two individual candidates proves nothing about their
    siblings. Even three pairwise intersecting domains can lack a common version.
    """
    versions = {
        fd: {_runtime(s) for s in candidates}
        for fd, candidates in domains.items()
        if candidates and all(_runtime(s) for s in candidates)
    }
    if not versions or set.intersection(*versions.values()):
        return None
    for fd in sorted(versions, reverse=True):
        rest = [v for k, v in versions.items() if k != fd]
        if rest and not set.intersection(*rest):
            del versions[fd]
    members = tuple(sorted(versions))
    return ObstructionCore(
        core_id=f"H1-ASUP-DUP-{'-'.join(members)}",
        kind="asup.duplicate",
        members=members,
        clauses=tuple(f"{fd}:asupersync in {sorted(versions[fd])}" for fd in members),
        detail=f"No single asupersync version is available across {', '.join(members)}.",
        prescription_beads=("NFp4-01", "FD-ASUP-01", "FD-FMCP-01"),
        prescription=f"Align the asupersync requirements of {', '.join(members)} via NFp4-01.",
    )


def _assignment_key(chosen, weights):
    return (
        sum(weights.get(fd, 1) * s.commit_distance for fd, s in chosen.items()),
        tuple(chosen[fd].commit for fd in sorted(chosen)),
    )


def _weighted_search(domains, weights, deadline):
    """Specialized weighted partial MaxSAT for one shared runtime.

    Each sibling has an exactly-one clause. A candidate implies a runtime
    literal (or none), and rejecting that candidate saves its weighted cost.
    Propagating a runtime that empties any domain learns a unit exclusion
    for that version. Jump straight back to the decision that bound it.
    """
    order = sorted(domains, key=lambda fd: (len(domains[fd]), fd))
    learned = set()
    best_key = best = None
    chosen = {}
    for depth, fd in enumerate(order):
        # The only prefix still undecided about the runtime is the cheapest
        # unconstrained candidate at each earlier sibling.
        free = None
        seen = set()
        for candidate in domains[fd]:
            if time.monotonic() >= deadline:
                raise TimeoutError
            version = _runtime(candidate)
            if not version:
                free = free or candidate
                continue
            if version in learned or version in seen:
                continue
            seen.add(version)
            trial = {**chosen, fd: candidate}
            for other in order[depth + 1 :]:
                # With the runtime fixed, all remaining costs are independent.
                for option in domains[other]:
                    if time.monotonic() >= deadline:
                        raise TimeoutError
                    if _runtime(option) in ("", version):
                        trial[other] = option
                        break
                else:
                    learned.add(version)
                    break
            else:
                key = _assignment_key(trial, weights)
                if best_key is None or key < best_key:
                    best_key, best = key, trial
        if free is None:
            return best
        chosen[fd] = free
    return chosen if best_key is None or _assignment_key(chosen, weights) < best_key else best


def _topo_bisect(domains, weights):
    """Resolve the runtime first, then binary-search its dependent leaves.

    Compatibility is not monotone in commit order. Index each leaf by
    version and retain the nearest commit for each key, including wildcard.
    """
    index = {}
    for fd, candidates in domains.items():
        choices = {}
        for st in candidates:
            choices.setdefault(_runtime(st), st)
        index[fd] = (sorted(choices), choices)
    versions = sorted({v for keys, _ in index.values() for v in keys})
    best_key = best = None
    for version in versions or [""]:
        chosen = {}
        for fd, (keys, choices) in index.items():
            i = bisect.bisect_left(keys, version)
            options = [choices[""]] if "" in choices else []
            if i < len(keys) and keys[i] == version:
                options.append(choices[keys[i]])
            if not options:
                break
            chosen[fd] = min(options, key=lambda s: (s.commit_distance, s.commit))
        else:
            key = _assignment_key(chosen, weights)
            if best_key is None or key < best_key:
                best_key, best = key, chosen
    return best


def solve_compatibility_graph(
    stalks_by_fd: dict[str, list[StalkCandidate]],
    target_toolchain: str = "nightly-2026-08-31",
    target_serde_json: str = "1.0.154",
    clause_cap: int = MAXSAT_CLAUSE_CAP,
    wall_cap_s: float = MAXSAT_WALL_CAP_S,
    force_topo_bisect: bool = False,
    weights: dict[str, int] | None = None,
) -> dict[str, object]:
    """Minimize weighted pin distance under local and shared-runtime constraints."""
    t0 = time.monotonic()
    fd_ids = sorted(stalks_by_fd.keys())
    weights = weights or {}
    if weights.keys() - stalks_by_fd.keys() or any(
        type(w) is not int or w <= 0 for w in weights.values()
    ):
        raise ValueError("expected positive integer weights for known siblings")
    ast_rejected = 0
    valid_stalks: dict[str, list[StalkCandidate]] = {}
    unary_obstructions: list[ObstructionCore] = []

    for fd in fd_ids:
        cands = sorted(stalks_by_fd[fd], key=lambda s: (s.commit_distance, s.commit))
        passing: list[StalkCandidate] = []
        rejected = []
        for st in cands:
            if st.fd_id != fd or st.commit_distance < 0:
                raise ValueError(f"invalid candidate for {fd}")
            if st.ast_errors:
                ast_rejected += 1
            obs = _stalk_local_obstructions(st, target_toolchain, target_serde_json)
            if not obs:
                passing.append(st)
            else:
                rejected.append((st, obs))
        valid_stalks[fd] = passing
        if not cands:
            unary_obstructions.append(ObstructionCore(
                f"H1-EMPTY-{fd}", "empty-domain", (fd,), (f"{fd}:no candidates",),
                f"No candidate supplied for {fd}.", (fd,), f"Supply a committed revision for {fd}.",
            ))
        elif not passing:
            if len(rejected) == 1:
                unary_obstructions.extend(rejected[0][1])
            else:
                # One failed clause per alternative suffices to exhaust this domain.
                causes = [(st, obs[0]) for st, obs in rejected]
                unary_obstructions.append(ObstructionCore(
                    f"H1-DOMAIN-{fd}", "no-valid-candidate", (fd,),
                    tuple(f"{s.commit}: {c.kind}: {c.clauses[0]}" for s, c in causes),
                    f"Every candidate for {fd} violates a local constraint.",
                    tuple(sorted({b for _, c in causes for b in c.prescription_beads})),
                    " ".join(dict.fromkeys(c.prescription for _, c in causes)),
                ))

    # Estimate pairwise clause budget
    est_clauses = sum(len(v) for v in valid_stalks.values())
    for i, a in enumerate(fd_ids):
        for b in fd_ids[i + 1 :]:
            est_clauses += len(valid_stalks[a]) * len(valid_stalks[b])

    deadline = t0 + wall_cap_s
    use_bisect = force_topo_bisect or est_clauses > clause_cap or time.monotonic() >= deadline
    best_assignment = None
    if not unary_obstructions:
        if not use_bisect:
            try:
                best_assignment = _weighted_search(valid_stalks, weights, deadline)
            except TimeoutError:
                use_bisect = True
        if use_bisect:
            best_assignment = _topo_bisect(valid_stalks, weights)

    cores = unary_obstructions
    if best_assignment is None:
        conflict = _runtime_obstruction(valid_stalks)
        if conflict:
            cores.append(conflict)
        if not cores:
            raise RuntimeError("no assignment and no unsatisfiable constraint")
    cores_sorted = sorted(cores, key=lambda core: core.core_id)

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

    staging_dir = admission_scratch_dir()
    return {
        "schema": STACK_PLAN_SCHEMA,
        "solver_mode": "topo-bisect" if use_bisect else "maxsat-cdcl",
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
        "commit_distance_l1": (
            sum(s.commit_distance for s in best_assignment.values())
            if best_assignment is not None else -1
        ),
        "weighted_distance": (
            sum(weights.get(fd, 1) * s.commit_distance for fd, s in best_assignment.items())
            if best_assignment is not None else -1
        ),
        "static_ast_rejected_count": ast_rejected,
        "sibling_count": len(fd_ids) - int("CORE" in stalks_by_fd),
        "solve_s": round(time.monotonic() - t0, 6),
        # A read-only static solve does not run a cold/warm Cargo build.
        "cold_s": None,
        "warm_s": None,
        "peak_rss_mib": None,
        "crate_count": None,
        "staging_dir": str(staging_dir),
        "depgraph_salt_outside_repo": not staging_dir.is_relative_to(ROOT),
    }


def solve_live_stack(
    root: Path = ROOT,
    include_live_heads: bool = True,
    force_topo_bisect: bool = False,
) -> dict[str, object]:
    """Read all 18 foundations from franken-stack.lock and run MaxSAT / H1 solver read-only."""
    root = root.resolve()
    before = protected(root)
    core = git(root, "rev-parse", "HEAD").decode().strip()
    stack_data = tomllib.loads(git(root, "show", core + ":franken-stack.lock").decode())
    target_tc = str(stack_data.get("toolchain", "nightly-2026-08-31"))
    target_serde = str(stack_data.get("json_library", {}).get("version", "1.0.154"))
    foundations = stack_data.get("foundation", [])
    sibling_pins = {
        (root / row.get("path", "../" + row["name"])).resolve(): row["git_rev"]
        for row in foundations if "git_rev" in row
    }

    # Freeze each revision once. Overlap only immutable Git reads, keeping
    # observations and diagnostic order independent of worker completion.
    heads = {}
    sources = []
    for row in foundations:
        repo = (root / row.get("path", "../" + row["name"])).resolve()
        if "git_rev" not in row:
            continue
        pin = row["git_rev"]
        if include_live_heads and (repo / ".git").exists():
            heads[repo] = git(repo, "rev-parse", "HEAD").decode().strip()
        if row["id"] in IN_PROCESS:
            sources.append((repo, pin))
            if heads.get(repo, pin) != pin:
                sources.append((repo, heads[repo]))
    sources.append((root, core))
    start = time.monotonic()
    with ThreadPoolExecutor(max_workers=3) as pool:
        scans = dict(zip(sources, pool.map(_scan_modules, sources), strict=True))
    scan_elapsed = time.monotonic() - start

    core_row = {"id": "CORE", "name": root.name}
    core_candidate = _probe_sibling_stalk(
        core_row, root, core, core, target_tc, scans, sibling_pins
    )
    stalks_by_fd = {"CORE": [core_candidate]}
    siblings_summary: list[dict[str, object]] = []
    for row in foundations:
        fd_id = str(row["id"])
        name = str(row["name"])
        pin_rev = str(row.get("git_rev", "external"))
        rel_path = row.get("path")
        repo_dir = (root / str(rel_path)).resolve() if rel_path else (root.parent / name).resolve()
        revs = [pin_rev]
        if heads.get(repo_dir, pin_rev) != pin_rev:
            revs.append(heads[repo_dir])
        cands = [
            _probe_sibling_stalk(row, repo_dir, rev, pin_rev, target_tc, scans, sibling_pins)
            for rev in revs
        ]
        pin_stalk = cands[0]

        stalks_by_fd[fd_id] = cands
        siblings_summary.append(
            {
                "id": fd_id,
                "name": name,
                "pin_rev": pin_rev,
                "candidates_probed": len(cands),
                "pin_toolchain": pin_stalk.toolchain,
                "pin_ast_errors": len(pin_stalk.ast_errors),
                "pin_scan_s": round(pin_stalk.scan_s, 6),
                "pin_module_findings": list(pin_stalk.ast_errors),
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
        weights={row["id"]: row.get("weight", 1) for row in foundations},
    )
    after = protected(root)
    plan["siblings"] = siblings_summary
    plan["core_commit"] = core
    plan["static_ast_s"] = round(scan_elapsed, 6)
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
                f"H1_cores={len(plan['h1_obstruction_cores'])}, solve={plan['solve_s']}s)"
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
        root = Path(tempfile.mkdtemp(prefix="frob-first-", dir=admission_scratch_dir()))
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
