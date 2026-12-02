"""Check the native MuJoCo engine against the project's oracle register."""

import hashlib
from pathlib import Path
import tomllib


REGISTER = Path(__file__).resolve().parents[3] / "crates/frob-conformance/registry/oracles.toml"


def registered_pin():
    with REGISTER.open("rb") as registry:
        rows = tomllib.load(registry)["oracle"]
    return next(row["pin"] for row in rows if row["id"] == "mujoco-c-f64")


def verify_engine(engine, *, pin=None):
    """Return (release, native digest). Only the admission probe can bootstrap an empty pin."""
    if pin is None:
        pin = registered_pin()
        if not pin["sha256"]:
            raise ValueError("MuJoCo capture requires a pinned native library digest")
    version = engine.mj_versionString()
    if version != pin["value"] or engine.__version__ != version:
        raise ValueError(f"expected MuJoCo {pin['value']}, got native {version}, bindings {engine.__version__}")
    root = Path(engine.__file__).parent
    libraries = [root / f"libmujoco.so.{version}", root / "mujoco.dll",
                 root / f"libmujoco.{version}.dylib", root / "mujoco.framework/Versions/A/mujoco"]
    library = next((p for p in libraries if p.is_file()), None)
    if library is None:
        raise ValueError("could not locate native MuJoCo library in the installed wheel")
    digest = hashlib.sha256(library.read_bytes()).hexdigest()
    if pin["sha256"] and pin["sha256"] != digest:
        raise ValueError(f"MuJoCo binary mismatch: expected {pin['sha256']}, got {digest}")
    return version, digest
