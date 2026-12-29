"""Shared inputs and binary fixture encoding for the BD-067 reference captures."""
import argparse
import contextlib
from datetime import datetime, timezone
import hashlib
import json
import math
import os
from pathlib import Path
import platform
import shutil
import subprocess
import sys
import tarfile
import tempfile
import tomllib

import mujoco
import numpy as np

from engine_pin import REGISTER, verify_engine

HERE = Path(__file__).resolve().parent
MODELS = HERE.parent / "models.toml"
FIXTURES = HERE.parents[2] / "tests/fixtures/oracle"
MAX_BYTES = 512 * 1024 * 1024


def digest(data):
    return hashlib.sha256(data).hexdigest()


def line(obj):
    return (json.dumps(obj, sort_keys=True, separators=(",", ":"), allow_nan=False) + "\n").encode()


def parser(description):
    p = argparse.ArgumentParser(description=description)
    p.add_argument("--robot", required=True)
    p.add_argument("--models", type=Path, default=MODELS)
    p.add_argument("--checkout", type=Path, required=True, help="Git repository containing the pinned model commit")
    p.add_argument("--pin", required=True, help="Registered MuJoCo release")
    p.add_argument("--out", required=True, type=Path)
    return p


def checked_version(pin):
    version = mujoco.mj_versionString()
    print(version, flush=True)
    if version != pin:
        raise ValueError(f"requested MuJoCo {pin}, installed {version}")
    return verify_engine(mujoco)


def load_robot(args):
    rows = tomllib.loads(args.models.read_text())["model"]
    matches = [row for row in rows if row["name"] == args.robot]
    if len(matches) != 1:
        raise ValueError("expected one matching model record")
    row = matches[0]
    commit, folder, entry = row["commit"], Path(row["path"]), Path(row["entry"])
    if len(commit) != 40 or any(ch not in "0123456789abcdef" for ch in commit):
        raise ValueError("model record needs a full Git commit")
    if any(p.is_absolute() or ".." in p.parts or not p.parts for p in (folder, entry)):
        raise ValueError("invalid model location")
    if row["redistribution"] not in ("allowed-with-notice", "allowed") or not row["text_sha256"]:
        raise ValueError("model licence is missing or does not permit redistribution")
    with tempfile.TemporaryDirectory(prefix="frob-model-") as tmp:
        root = Path(tmp)
        # Load only tracked bytes from the recorded commit, including nested meshes/includes.
        with tempfile.TemporaryFile() as archive:
            # Archive the model tree itself. Filtering a whole-repository archive
            # by path can still fetch unrelated blobs in a partial Git clone.
            subprocess.run(["git", "-C", str(args.checkout), "archive", f"{commit}:{folder.as_posix()}"],
                           check=True, stdout=archive)
            archive.seek(0)
            with tarfile.open(fileobj=archive, mode="r:") as tar:
                for member in tar:
                    if not (member.isdir() or member.isreg()):
                        raise ValueError("model archive contains a non-regular entry")
                    tar.extract(member, root, filter="data")  # ubs:ignore — PEP 706 filter="data" + regular/dir guard blocks path traversal
        model_file = root / entry
        licence = (root / "LICENSE").read_bytes()
        if digest(licence) != row["text_sha256"]:
            raise ValueError("model licence digest differs from the record")
        model = mujoco.MjModel.from_xml_path(str(model_file))
        return model, row, digest(model_file.read_bytes())


@contextlib.contextmanager
def new_file(path):
    path.parent.mkdir(parents=True, exist_ok=True)
    with tempfile.NamedTemporaryFile(dir=path.parent, delete=False) as handle:
        tmp = Path(handle.name)
    try:
        with tmp.open("wb") as output:
            yield output
        os.link(tmp, path)  # Atomic publication, including concurrent capture attempts.
    finally:
        tmp.unlink(missing_ok=True)


def model_key(row):
    return {k: row[k] for k in ("name", "commit", "path", "entry")}


def compiled_model_inventory(model):
    """Record exactly the compiled bodies captured by FK, excluding only the world."""
    bodies = [{"id": i, "name": model.body(i).name, "parent_id": int(model.body_parentid[i]),
               "mass_kg": float(model.body_mass[i])} for i in range(1, model.nbody)]
    return {"nq": model.nq, "nv": model.nv, "actuator_count": model.nu, "body_count": len(bodies),
            "bodies": bodies, "total_mass_kg": math.fsum(b["mass_kg"] for b in bodies)}


def publication(path, canonical_path):
    """Return the registry status, enforcing admission for repository outputs."""
    oracle = next(r for r in tomllib.loads(REGISTER.read_text())["oracle"] if r["id"] == "mujoco-c-f64")
    status = oracle["admission"]["status"]
    if path.resolve().is_relative_to(FIXTURES.resolve()):
        if status != "admitted":
            raise ValueError("repository fixture publication requires an admitted oracle; use scratch for a trial capture")
        if canonical_path is None or path.resolve() != canonical_path.resolve():
            raise ValueError("repository fixtures require the canonical input and filename")
    return status


def write_capture(path, header, payload):
    def write():
        payload.seek(0)
        with new_file(path) as output:
            output.write(line(header))
            shutil.copyfileobj(payload, output, length=1024 * 1024)

    if path.resolve().is_relative_to(FIXTURES.resolve()):
        import fcntl
        with (FIXTURES / "CAPTURES.log").open("ab+") as log:
            fcntl.flock(log, fcntl.LOCK_EX)
            write()
            start = log.seek(0, os.SEEK_END)
            try:
                log.write(line({"path": str(path.resolve().relative_to(FIXTURES.resolve())),
                                "data_sha256": header["data_sha256"], "pin": header["pin"],
                                "captured": header["captured"]}))
                log.flush()
            except OSError:
                log.truncate(start)
                path.unlink()
                raise
    else:
        write()


def load_states(path, model, row):
    width = model.nq + 2 * model.nv
    with path.open("rb") as handle:
        header = handle.readline(65537)
        if len(header) > 65536 or not header.endswith(b"\n"):
            raise ValueError("invalid configuration header")
        meta = json.loads(header)
        if not isinstance(meta, dict):
            raise ValueError("invalid configuration header")
        if (meta.get("schema") != "frob.oracle.configs/1" or meta.get("model") != model_key(row)
                or (meta.get("nq"), meta.get("nv")) != (model.nq, model.nv)):
            raise ValueError("configurations belong to a different model or layout")
        count = meta["count"]
        if type(count) is not int or not 1 <= count or not 0 < count * width * 8 <= MAX_BYTES:
            raise ValueError("configuration count exceeds bounds")
        size = count * width * 8
        payload = handle.read(size + 1)
        if len(payload) != size or digest(payload) != meta["data_sha256"]:
            raise ValueError("configuration payload length or digest mismatch")
    states = np.frombuffer(payload, dtype="<f8").reshape(count, width)
    if not np.isfinite(states).all():
        raise ValueError("nonfinite configuration")
    for j in range(model.njnt):
        kind, start = model.jnt_type[j], model.jnt_qposadr[j]
        if kind in (mujoco.mjtJoint.mjJNT_FREE, mujoco.mjtJoint.mjJNT_BALL):
            q = start + (3 if kind == mujoco.mjtJoint.mjJNT_FREE else 0)
            if np.any(np.abs(np.linalg.norm(states[:, q:q+4], axis=1) - 1) > 1e-12):
                raise ValueError("configuration contains a non-unit quaternion")
    h = hashlib.sha256(header)
    h.update(payload)
    return states, h.hexdigest()


def capture(args, script, fixture_kind, layout, evaluate):
    version, native_digest = checked_version(args.pin)
    model, row, model_hash = load_robot(args)
    states, config_hash = load_states(args.configs, model, row)
    name = f"{fixture_kind}.{version}.{row['commit'][:12]}.fixture"
    expected = FIXTURES / args.robot / name if args.models.resolve() == MODELS.resolve() else None
    status = publication(args.out, expected)
    columns, conventions = layout(model)
    data = mujoco.MjData(model)
    with tempfile.TemporaryFile() as payload:
        hasher = hashlib.sha256()
        for state in states:
            values = np.asarray(evaluate(model, data, state), dtype="<f8").ravel()
            if not np.isfinite(values).all():
                raise ValueError("nonfinite oracle result")
            encoded = values.tobytes()
            hasher.update(encoded)
            payload.write(encoded)
        scripts = [Path(script), Path(__file__), HERE / "engine_pin.py"]
        def source(p):
            return {"path": "tools/oracle/mujoco-c-f64/" + p.name, "sha256": digest(p.read_bytes())}
        header = {
            "schema": "frob.oracle.fixture/1", "oracle": "mujoco-c-f64", "kind": "oracle",
            "fixture_kind": fixture_kind, "robot": args.robot, "pin": version, "native_sha256": native_digest,
            "admission_at_capture": status, "claim": "parity",
            "captured": datetime.now(timezone.utc).date().isoformat(), "count": len(states),
            "model_commit": row["commit"], "model_licence": {"spdx": row["spdx"], "text_sha256": row["text_sha256"]},
            "compiled_model": compiled_model_inventory(model),
            "environment": {"system": platform.system(), "machine": platform.machine(), "numpy": np.__version__},
            "script": source(scripts[0]), "code_inputs": [source(p) for p in scripts[1:]],
            "inputs": [{"path": (Path(row["path"]) / row["entry"]).as_posix(), "sha256": model_hash},
                       {"path": args.configs.name, "sha256": config_hash}],
            "units": "SI", "layout": columns, "conventions": conventions,
            "tolerance_note": "Binary64 reference values; consuming parity tests define tolerances.",
            "data_sha256": hasher.hexdigest(),
        }
        write_capture(args.out, header, payload)
    print(header["data_sha256"])


def run(main):
    try:
        main()
    except (ValueError, KeyError, TypeError, OSError, subprocess.CalledProcessError, mujoco.FatalError) as exc:
        print(f"capture failed: {exc}", file=sys.stderr)
        raise SystemExit(2) from None
