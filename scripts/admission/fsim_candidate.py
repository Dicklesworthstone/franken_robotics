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
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT))
from tools.oracle import fsim_g1_reference as pinned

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


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--candidate", required=True, help="full forward commit")
    parser.add_argument("--tree", required=True, help="expected Git tree")
    parser.add_argument(
        "--lock-sha256", required=True, help="expected FrankenSim Cargo.lock hash"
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
