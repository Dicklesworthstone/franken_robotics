"""Pinned G1 state projection for BD-038 diagnostics, independent of the worker."""

import argparse
import hashlib
import json
import math
import os
import struct
import subprocess
import sys
import tempfile
import time
import tomllib
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
FIXTURES = ROOT / "tests/fixtures/oracle/fsim"
PROBE = ROOT / "crates/frob-fsim/intree-probe"
ENVELOPE = ROOT / "scripts/lib/envelope.sh"
ENVELOPE_GUARD = ROOT / "scripts/lib/envelope_guard.py"
WINDOWS, STEPS, JOINTS = 8, 250, 29
PARTITION = struct.Struct("<QQQ")
MASK = (1 << 64) - 1
BD038_SEED = 38
SCHEMA = "frob.g1-state-projection/1"
UNAVAILABLE = ["events", "energy_ledger", "worker_digest"]


def schedule(seed=BD038_SEED):
    """Single input for the probe and the future job's control block."""
    if type(seed) is not int or not 0 <= seed <= MASK:
        raise ValueError("seed must be a u64")
    block = bytearray()
    for _ in range(WINDOWS * STEPS * JOINTS):
        seed = (seed + 0x9E3779B97F4A7C15) & MASK
        z = seed
        z = ((z ^ (z >> 30)) * 0xBF58476D1CE4E5B9) & MASK
        z = ((z ^ (z >> 27)) * 0x94D049BB133111EB) & MASK
        z ^= z >> 31
        block.extend(struct.pack("<d", ((z >> 48) - 32768) * 2**-28))
    return bytes(block)


def sha(data):
    return hashlib.sha256(data).hexdigest()


def canonical(value):
    return (
        json.dumps(value, sort_keys=True, separators=(",", ":"), allow_nan=False) + "\n"
    ).encode()


def parse_json(data, source):
    try:
        return json.loads(data)
    except (json.JSONDecodeError, UnicodeDecodeError) as exc:
        raise ValueError(f"{source}: invalid JSON") from exc


def projection(pin, layout, seed, controls):
    """The archived fixture defines the state order. It provides no state samples."""
    names = [
        f"{group}.{entry.split(':')[1]}"
        for group, entries in (
            ("q", layout["position_coords"]),
            ("v", layout["velocity_coords"]),
        )
        for entry in entries
    ]
    if (
        len(set(names)) != 71
        or len(names) != 71
        or len(layout["joint_names"]) != JOINTS
    ):
        raise ValueError("invalid G1 projection layout")
    return {
        "schema": SCHEMA,
        "model": "unitree_g1_29dof",
        "pin": pin,
        "layout_sha256": sha(canonical(layout)),
        "columns": names,
        "unavailable": UNAVAILABLE,
        "dt": [1, 1000],
        "sample": "post-step",
        "encoding": "f64-le-column-major",
        "seed": seed,
        "control_sha256": sha(controls),
    }


def read_header(stream, expected, side):
    line = stream.readline(16385)
    if len(line) > 16384 or not line.endswith(b"\n"):
        raise ValueError(f"{side}: missing or oversized header")
    if line != canonical(expected):
        actual = parse_json(line, side)
        if isinstance(actual, dict):
            for key, value in expected.items():
                if key not in actual or canonical(actual[key]) != canonical(value):
                    raise ValueError(f"{side}: input mismatch at {key}")
        raise ValueError(f"{side}: unexpected or noncanonical header")


def read_window(stream, index, columns, side):
    marker = stream.read(PARTITION.size)
    if marker != PARTITION.pack(index, index * STEPS, STEPS):
        raise ValueError(f"{side}: invalid or missing window {index}")
    size = STEPS * len(columns) * 8
    block = stream.read(size)
    if len(block) != size:
        raise ValueError(f"{side}: short state block in window {index}")
    for i, (value,) in enumerate(struct.iter_unpack("<d", block)):
        if not math.isfinite(value):
            raise ValueError(
                f"{side}: nonfinite {columns[i // STEPS]} at tick {index * STEPS + i % STEPS}"
            )
    return block


def compare(left, right, expected):
    """Compare explicit inputs first, then one pair of windows at a time."""
    read_header(left, expected, "left")
    read_header(right, expected, "right")
    columns = expected["columns"]
    for index in range(WINDOWS):
        a = read_window(left, index, columns, "left")
        b = read_window(right, index, columns, "right")
        if a == b:
            continue
        # Storage is column-major, but "first" is chronological, then column order.
        for row in range(STEPS):
            for col, field in enumerate(columns):
                offset = 8 * (col * STEPS + row)
                x, y = (struct.unpack_from("<Q", block, offset)[0] for block in (a, b))
                if x != y:
                    return {
                        "status": "different",
                        "window": index,
                        "tick": index * STEPS + row,
                        "field": field,
                        "left_bits": f"{x:016x}",
                        "right_bits": f"{y:016x}",
                    }
    if left.read(1) or right.read(1):
        raise ValueError("extra data after window 7")
    return {
        "status": "equal",
        "window_rows": [STEPS] * WINDOWS,
        "ticks": WINDOWS * STEPS,
    }


def blake3(path):
    raw = subprocess.check_output(["b3sum", "--no-names", "--", path], timeout=30)
    return raw.decode().strip()


def git(repo, *args):
    return subprocess.check_output(
        ["git", "--no-optional-locks", "-C", repo, *args], timeout=90
    )


def snapshot(repo):
    return git(repo, "rev-parse", "HEAD").decode().strip(), sha(
        git(repo, "status", "--porcelain")
    )


def read_fixture(raw):
    # fsim_g1_digest.sh hashes the exact bytes with only this field zeroed.
    # The coordinate labels come from the fixture, not the probe stdout.
    fixture = tomllib.loads(raw.decode())
    digest = fixture["bytes_sha256"]
    field = f'bytes_sha256 = "{digest}"'.encode()
    masked = b'bytes_sha256 = "' + b"0" * 64 + b'"'
    if raw.count(field) != 1 or sha(raw.replace(field, masked, 1)) != digest:
        raise ValueError("original G1 fixture hash mismatch")
    return fixture


def inputs(pin):
    lock = tomllib.loads((ROOT / "franken-stack.lock").read_text())
    foundations = {item["id"]: item for item in lock["foundation"]}
    revisions = {
        name: foundations[key]["git_rev"]
        for name, key in (("frankensim", "FD-FSIM"), ("asupersync", "FD-ASUP"))
    }
    fixture = read_fixture((FIXTURES / "g1_fd_digest.toml").read_bytes())
    recorded = dict(
        line.split(": ", 1) for line in (FIXTURES / "PIN.txt").read_text().splitlines()
    )
    if (
        pin != revisions["frankensim"]
        or pin != fixture["pin"]
        or pin != recorded["pin"]
    ):
        raise ValueError("pin mismatch between request, stack or G1 fixture")
    if (
        sha((ROOT / fixture["script"]["path"]).read_bytes())
        != fixture["script"]["sha256"]
    ):
        raise ValueError("original G1 producer hash mismatch")
    payload = fixture["payload"]
    for name in ("toolchain", "rustc_version", "capture_log_blake3"):
        if recorded[name] != payload[name]:
            raise ValueError(f"original G1 record mismatch: {name}")
    if blake3(ROOT / payload["capture_log"]) != payload["capture_log_blake3"]:
        raise ValueError("original G1 capture log hash mismatch")
    if (
        blake3(ROOT / "crates/frob-fsim/src/referee/digest.rs")
        != payload["digest_source_blake3"]
    ):
        raise ValueError("digest source mismatch")
    return revisions, payload


def check_pins(revisions):
    receipt = (ROOT / "receipts/HEAD").read_text().strip()
    path = ROOT / "receipts" / f"{receipt}.json"
    if len(receipt) != 64 or blake3(path) != receipt:
        raise ValueError("unresolved stack receipt")
    prior = {s["fd"]: s["rev"] for s in parse_json(path.read_bytes(), path)["siblings"]}
    root_lock = (ROOT / "Cargo.lock").read_bytes()
    if not tomllib.loads(root_lock.decode())["package"]:
        raise ValueError("empty workspace lock")
    info = {
        "receipt_blake3": receipt,
        "root_lock_sha256": sha(root_lock),
        "stack_sha256": sha((ROOT / "franken-stack.lock").read_bytes()),
    }
    for name, rev in revisions.items():
        repo = ROOT.parent / name
        if (
            git(repo, "rev-parse", "--verify", rev + "^{commit}").decode().strip()
            != rev
        ):
            raise ValueError(f"unresolved pin for {name}")
        head, status = snapshot(repo)
        left, right = map(
            int,
            git(
                repo, "rev-list", "--left-right", "--count", rev + "..." + head
            ).split(),
        )
        source_lock = git(repo, "show", rev + ":Cargo.lock")
        if not tomllib.loads(source_lock.decode())["package"]:
            raise ValueError(f"missing packages in {name} lock")
        info[name] = {
            "pin": rev,
            "head": head,
            "status_sha256": status,
            "pinned_lock_sha256": sha(source_lock),
            "receipt_rev": prior["FD-FSIM" if name == "frankensim" else "FD-ASUP"],
            "drift": "divergence" if left else "fast-forward" if right else "on-pin",
        }
    print(json.dumps(info, sort_keys=True), file=sys.stderr, flush=True)
    return info


def verify_archive(data, rev):
    # Git stores the commit ID in the first two tar blocks.
    recorded = subprocess.run(
        ["git", "get-tar-commit-id"],
        input=data[:1024],
        stdout=subprocess.PIPE,
        timeout=10,
        check=False,
    )
    if recorded.returncode or recorded.stdout.strip() != rev.encode():
        raise ValueError(f"archive does not identify pinned commit {rev}")


def export(root, revisions, info):
    # Bracket all checkout access with the HEAD/status checks. From here on
    # only read committed objects, with the work tree explicitly set to scratch.
    # Peer commits during the long extraction cannot change a pinned archive.
    objects = {}
    for name in revisions:
        repo = ROOT.parent / name
        objects[name] = os.fsdecode(
            git(repo, "rev-parse", "--absolute-git-dir")
        ).strip()
        if snapshot(repo) != (info[name]["head"], info[name]["status_sha256"]):
            raise RuntimeError(f"{name} changed during export")
    for name, rev in revisions.items():
        include = ["Cargo.lock", "Cargo.toml", "LICENSE", "README.md", "assets"]
        if name == "frankensim":
            # As in BD-007, export the complete pinned tree. Transitive crates
            # compile in assets outside crates/ (including data/matdb TSVs).
            include = []
        else:
            include.extend(
                [
                    "build.rs",
                    "src",
                    "asupersync-browser-core",
                    "asupersync-macros",
                    "asupersync-tokio-compat",
                    "asupersync-wasm",
                    "asupersync-zstd",
                    "conformance",
                    "drop_unwrap_finder",
                    "franken_decision",
                    "franken_evidence",
                    "franken_kernel",
                    "frankenlab",
                ]
            )
        dest = root / name
        dest.mkdir()
        data = subprocess.check_output(
            [
                "git",
                "--no-optional-locks",
                "--no-lazy-fetch",
                f"--git-dir={objects[name]}",
                f"--work-tree={dest}",
                "archive",
                rev,
                "--",
                *include,
            ],
            cwd=dest,
            timeout=300,
        )
        verify_archive(data, rev)
        subprocess.run(
            ["tar", "-xf", "-", "-C", dest],
            input=data,
            check=True,
            timeout=300,
        )
        del data
        if sha((dest / "Cargo.lock").read_bytes()) != info[name]["pinned_lock_sha256"]:
            raise ValueError(f"{name} exported lock mismatch")
    probe = root / "frankensim/apps/frob-digest-probe"
    probe.mkdir(parents=True)
    (probe / "src").mkdir()
    for source, name in (
        (PROBE / "Cargo.toml", "Cargo.toml"),
        (PROBE / "src/main.rs", "src/main.rs"),
        (ROOT / "crates/frob-fsim/src/referee/digest.rs", "src/digest.rs"),
        (root / "frankensim/Cargo.lock", "Cargo.lock"),
    ):
        (probe / name).write_bytes(source.read_bytes())
    (root / "scripts/lib").mkdir(parents=True, exist_ok=True)
    (root / "scripts/lib/envelope.sh").write_bytes(ENVELOPE.read_bytes())
    (root / "scripts/lib/envelope_guard.py").write_bytes(ENVELOPE_GUARD.read_bytes())
    (root / "envelope.sh").write_bytes(ENVELOPE.read_bytes())
    (root / "run.sh").write_text(RUNNER)
    return probe


# Executed only inside the self-contained archive by rch exec --job.
RUNNER = r"""#!/usr/bin/env bash
set -eo pipefail
unset RUSTUP_TOOLCHAIN FRANKENSIM_DEPGRAPH_SALT FRANKENSIM_DEPGRAPH_RECEIPT
export FROB_REPO_ROOT="$PWD"
source ./scripts/lib/envelope.sh
mkdir results
out="$PWD/results"
for name in manifest.tsv properties.tsv; do
    test -s "frankensim/data/matdb/seed-v1/breath-woodwind-exhaled-coltman1966-nederveen1969/$name" || {
        echo "incomplete fs-material input: $name" >&2
        exit 1
    }
done
target="$(frob_target_dir frob-g1.XXXXXXXX)"
frob_disk_preflight "$target" 8
export CARGO_TARGET_DIR
CARGO_TARGET_DIR="$(mktemp -d "$target")"
cd frankensim/apps/frob-digest-probe
rustc -vV | tee "$out/rustc.txt"
cargo --version
if [ "$1" = check ]; then
    # Only capture shares its hour with a second independent build and replay.
    frob_envelope_run --cores 4 --wall-s 2150 -- cargo check -j 1 -p frob-digest-probe --all-targets
else
    frob_envelope_run --cores 4 --wall-s 1350 -- cargo build -j 1 -p frob-digest-probe
    binary="$CARGO_TARGET_DIR/debug/frob-digest-probe"
    frob_envelope_run --cores 1 --wall-s 120 -- "$binary" > "$out/legacy.txt"
    frob_envelope_run --cores 1 --wall-s 120 -- "$binary" --project-g1 > "$out/inputs.txt"
    cp projection.bin "$out/"
fi
cp Cargo.lock "$out/"
"""


def eligible_workers(channel, workers, requested=""):
    target = channel + "-x86_64-unknown-linux-gnu"
    selected = {name.strip() for name in requested.split(",") if name.strip()}
    ids = [
        w["id"]
        for w in workers
        if (not selected or w["id"] in selected)
        and target in (w.get("capabilities") or {}).get("rustup_toolchains", [])
    ]
    if not ids:
        scope = ",".join(sorted(selected)) or "fleet"
        raise RuntimeError(f"no RCH worker with {target} in {scope}")
    return ",".join(ids)


def cancellation_command(listing, pid, root):
    # RCH validates the wrapper's process birth time. Retained leases can
    # share a PID, and queued jobs do not yet have a remote build ID.
    leases = [
        job["lease"]
        for job in listing["jobs"]
        if job["wrapper_alive"] is True
        and job["owner_presence"] == "live"
        and job["lease"]["wrapper_pid"] == pid
    ]
    if len(leases) != 1:
        return None
    lease = leases[0]
    recovery = lease.get("recovery")
    if recovery is not None and recovery.get("project_root") != str(root):
        return None
    return ["rch", "jobs", "cancel", lease["identity"]["local_wrapper_id"]]


def cancel_own_job(root, proc):
    # Leave time in the 1750 s envelope for both a large fleet history
    # and cooperative cleanup after the capture's 1600 s deadline.
    listing = subprocess.check_output(["rch", "jobs", "--json"], timeout=80)
    jobs = parse_json(listing, "RCH jobs")["data"]
    command = cancellation_command(jobs, proc.pid, root)
    if proc.poll() is not None:
        return
    if command is None:
        raise RuntimeError(f"no unique live RCH wrapper for {root.name} pid {proc.pid}")
    wrapper = command[-1]
    print(f"Stopping {root.name} via {wrapper}", file=sys.stderr, flush=True)
    try:
        subprocess.run(command, stdout=sys.stderr, timeout=15, check=True)
    except subprocess.SubprocessError as error:
        # Cancellation can reach the worker even when the acknowledgement
        # is lost. Reconcile only this lease once its original owner exits.
        print(f"Unconfirmed cancellation: {error}", file=sys.stderr)
    try:
        proc.wait(timeout=10)
    except subprocess.TimeoutExpired:
        proc.terminate()
        try:
            proc.wait(timeout=5)
        except subprocess.TimeoutExpired:
            proc.kill()
            proc.wait(timeout=5)
    subprocess.run(
        ["rch", "jobs", "recover", wrapper, "--timeout-secs", "25"],
        stdout=sys.stderr,
        timeout=30,
        check=True,
    )


def remote(root, mode, eligible, deadline):
    # Each git archive lives in a new directory without .git. The runner's
    # exclusive mkdir refuses stale remote results before invoking Cargo.
    command = [
        "rch",
        "exec",
        "--job",
        "--require-remote",
        "--result-dir",
        "results",
        "--",
        "bash",
        "run.sh",
        mode,
        root.name,
    ]
    print(json.dumps(command), file=sys.stderr, flush=True)
    env = dict(
        os.environ,
        RCH_REQUIRE_REMOTE="1",
        RCH_BUILD_SLOTS="1",
        RCH_WORKERS=eligible,
        RCH_CANONICAL_PROJECT_ROOT=str(root.parent),
    )
    for key in (
        "RCH_WORKER",  # Both aliases have already been filtered into RCH_WORKERS.
        "RUSTUP_TOOLCHAIN",
        "FRANKENSIM_DEPGRAPH_SALT",
        "FRANKENSIM_DEPGRAPH_RECEIPT",
    ):
        env.pop(key, None)
    if time.monotonic() >= deadline:
        raise RuntimeError("export exhausted the offload budget")
    with (
        (root / "rch.log").open("xb") as log,
        subprocess.Popen(
            command, cwd=root, env=env, stdout=log, stderr=subprocess.STDOUT
        ) as proc,
    ):
        try:
            proc.wait(timeout=deadline - time.monotonic())
        except (subprocess.TimeoutExpired, KeyboardInterrupt):
            try:
                cancel_own_job(root, proc)
            finally:
                if proc.poll() is None:
                    proc.terminate()
                    try:
                        proc.wait(timeout=5)
                    except subprocess.TimeoutExpired:
                        proc.kill()
                        proc.wait()
            raise
    print(
        f"RCH exit {proc.returncode}, full output {root / 'rch.log'}", file=sys.stderr
    )
    if proc.returncode:
        subprocess.run(
            ["tail", "-50", root / "rch.log"], stdout=sys.stderr, check=True, timeout=10
        )
        if (root / "results/rustc.txt").is_file() and proc.returncode in (1, 101):
            raise ValueError(f"remote probe failed with exit {proc.returncode}")
        raise RuntimeError(f"RCH exit {proc.returncode}")
    return root / "results", proc.returncode


def scratch_base():
    path = subprocess.check_output(
        ["/bin/bash", ENVELOPE, "scratch-dir", "frob-g1"], timeout=10
    )
    base = Path(os.fsdecode(path).rstrip("\n")).parent.resolve(strict=True)
    if any(
        base.is_relative_to(d)
        for d in (ROOT, ROOT.parent / "frankensim", ROOT.parent / "asupersync")
    ):
        raise ValueError("scratch must be outside project checkouts")
    return base


def run_remote(mode, revisions, payload, controls=None):
    deadline = time.monotonic() + (1600 if mode == "capture" else 2450)
    base = scratch_base()
    info = check_pins(revisions)
    capabilities = subprocess.check_output(
        ["rch", "workers", "capabilities", "--json"], timeout=45
    )
    data = parse_json(capabilities, "worker capabilities")
    requested = ",".join(os.getenv(key, "") for key in ("RCH_WORKER", "RCH_WORKERS"))
    eligible = eligible_workers(
        payload["toolchain"], data["data"]["workers"], requested
    )
    subprocess.run(
        ["/bin/bash", ENVELOPE, "disk-preflight", base, "8"],
        check=True,
        timeout=20,
    )
    root = Path(tempfile.mkdtemp(prefix="frob-g1-", dir=base))
    print(f"scratch: {root}", file=sys.stderr, flush=True)
    probe = export(root, revisions, info)
    if controls is not None:
        (probe / "controls.f64le").write_bytes(controls)
    toolchain = tomllib.loads((root / "frankensim/rust-toolchain.toml").read_text())
    if toolchain["toolchain"]["channel"] != payload["toolchain"]:
        raise ValueError("archived toolchain disagrees with the 960-step oracle")
    info["model_source_sha256"] = sha(
        (root / "frankensim/crates/fs-mbd/src/robot_models.rs").read_bytes()
    )
    info["probe_sha256"] = sha((probe / "src/main.rs").read_bytes())
    if blake3(probe / "src/digest.rs") != payload["digest_source_blake3"]:
        raise ValueError("exported digest source mismatch")
    results, worker_exit = remote(root, mode, eligible, deadline)
    rustc = (results / "rustc.txt").read_text()
    if "host: x86_64-unknown-linux-gnu" not in rustc or not rustc.startswith(
        payload["rustc_version"] + "\n"
    ):
        raise RuntimeError(f"unexpected worker toolchain: {rustc}")
    resolved = (results / "Cargo.lock").read_bytes()
    packages = {
        p["name"]
        for p in tomllib.loads(resolved.decode())["package"]
        if "source" not in p
    }
    if not {"frob-digest-probe", "fs-blake3", "fs-ga", "fs-mbd"} <= packages:
        raise ValueError("incomplete probe lock")
    info.update(
        platform=rustc, probe_lock_sha256=sha(resolved), worker_exit=worker_exit
    )
    return root, info


def probe_fields(path):
    fields = {}
    for line in path.read_text().splitlines():
        key, sep, value = line.partition("=")
        if not sep or not key or not value or key in fields:
            raise ValueError(f"{path.name}: malformed or duplicate field {key!r}")
        fields[key] = value
    return fields


def validate_probe(results, payload, control_path):
    # Both outputs come from the same compiled model. A matching digest alone
    # cannot detect mislabeled columns, joint order, timebase or platform.
    legacy = probe_fields(results / "legacy.txt")
    layout = payload["layout"]
    expected = {
        key: str(payload[key])
        for key in (
            "fd_digest",
            "rollout_2s_digest",
            "rollout_steps",
            "links",
            "nq",
            "nv",
            "actuators",
            "mass_kg",
            "orientation_parameterization",
            "target_arch",
            "target_os",
        )
    }
    expected["rollout_h"] = "/".join(map(str, payload["rollout_h"]))
    expected["gravity_world_m_s2"] = ",".join(payload["gravity_world_m_s2"])
    for key in ("link_names", "joint_names", "joint_kinds"):
        expected[key] = ",".join(layout[key])
    for key, value in expected.items():
        if legacy.get(key) != value:
            raise ValueError(
                f"960-step regression: {key} differs from the frozen fixture"
            )
    identity = probe_fields(results / "inputs.txt")
    if identity.get("joint_names") != expected["joint_names"]:
        raise ValueError("upstream joint order changed")
    if identity.get("control_blake3") != blake3(control_path):
        raise ValueError("upstream consumed different control bytes")


def write_trace(source, target, header):
    with source.open("rb") as stream, target.open("xb") as dest:
        dest.write(canonical(header))
        for index in range(WINDOWS):
            block = read_window(stream, index, header["columns"], "capture")
            dest.write(PARTITION.pack(index, index * STEPS, STEPS))
            dest.write(block)
        if stream.read(1):
            raise ValueError("extra upstream samples")


def diagnostic(args):
    revisions, payload = inputs(args.pin)
    if args.mode == "check":
        root, info = run_remote("check", revisions, payload)
        return {"status": "checked", "scratch": str(root), **info}
    if args.seed != BD038_SEED:
        raise ValueError(f"BD-038 requires seed {BD038_SEED}")
    controls = schedule()
    header = projection(args.pin, payload["layout"], args.seed, controls)
    header["asupersync_pin"] = revisions["asupersync"]
    if args.mode == "compare":
        with args.left.open("rb") as left, args.right.open("rb") as right:
            return compare(left, right, header)
    root, info = run_remote("capture", revisions, payload, controls)
    results = root / "results"
    control_path = root / "frankensim/apps/frob-digest-probe/controls.f64le"
    validate_probe(results, payload, control_path)
    if sha(control_path.read_bytes()) != header["control_sha256"]:
        raise ValueError("schedule changed during capture")
    trace = root / "states.bin"
    write_trace(results / "projection.bin", trace, header)
    return {
        "status": "captured",
        "trace": str(trace),
        "controls": str(control_path),
        "window_rows": [STEPS] * WINDOWS,
        "legacy_steps": payload["rollout_steps"],
        "projection": header,
        **info,
    }


def protected_files():
    return {
        path.name: sha(path.read_bytes()) if path.is_file() else None
        for path in (
            FIXTURES / "g1_fd_digest.toml",
            FIXTURES / "g1_fd_digest.capture.log",
            FIXTURES / "PIN.txt",
            ROOT / "tools/oracle/fsim_g1_digest.sh",
        )
    }


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    modes = parser.add_subparsers(dest="mode", required=True)
    for name in ("check", "capture", "compare"):
        sub = modes.add_parser(name)
        sub.add_argument("--pin", required=True)
        if name != "check":
            sub.add_argument("--seed", type=int, default=BD038_SEED)
        if name == "compare":
            sub.add_argument("left", type=Path)
            sub.add_argument("right", type=Path)
    args = parser.parse_args()
    start = time.monotonic()
    before = protected_files()
    try:
        result = diagnostic(args)
        code = 2 if result["status"] == "different" else 0
    except (
        ValueError,
        KeyError,
        OSError,
        RuntimeError,
        subprocess.SubprocessError,
    ) as error:
        code = 3 if isinstance(error, (ValueError, KeyError)) else 4
        result = {"status": "invalid" if code == 3 else "blocked", "reason": str(error)}
        print(error, file=sys.stderr)
    if protected_files() != before:
        result = {"status": "invalid", "reason": "protected oracle changed"}
        code = 3
    result.update(scope=SCHEMA, duration_s=time.monotonic() - start, exit=code)
    print(json.dumps(result, sort_keys=True, allow_nan=False))
    return code


if __name__ == "__main__":
    sys.exit(main())
