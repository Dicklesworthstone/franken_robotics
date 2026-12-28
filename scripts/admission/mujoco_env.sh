#!/usr/bin/env bash
# Hermetic Pinned MuJoCo 3.2.7 f64 Oracle Provisioner & Runner (RCB-05C / NO_BEAD-6).
#
# Creates and verifies an isolated Python 3.12 virtual environment strictly under
# `${BIG_SCRATCH:-${TMPDIR:-/tmp}}/frob-oracle-venv/py312` using exact SHA-256 wheel
# hashes from `scripts/admission/requirements-oracle.lock` (ZERO mutation of system
# Python or repo tree, AGENTS.md Rules 2 & 6).
#
# Subcommands:
#   provision [--lock <file>] [--venv <dir>]
#   verify    [--venv <dir>] [--expected-native-sha256 <hex>] [--json]
#   run       [--venv <dir>] -- <python args...>
#   benchmark-ledger [--venv <dir>] [--out <json-path>]
#
# Fails closed loudly on corrupted wheel hash, wrong MuJoCo version, non-f64 dtype,
# or native library SHA-256 mismatch. Never deletes files or directories (Rule 6).
# Bash 3.2 (macOS) and Linux compatible.

set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)"
REPO_ROOT="$(cd "${SCRIPT_DIR}/../.." && pwd -P)"
DEFAULT_LOCK="${SCRIPT_DIR}/requirements-oracle.lock"
ORACLE_ROOT="${BIG_SCRATCH:-${TMPDIR:-/tmp}}/frob-oracle-venv"
DEFAULT_VENV="${ORACLE_ROOT}/py312"

# Verified MuJoCo 3.2.7 native shared library SHA-256 digests:
#   - Linux x86_64: matches crates/frob-conformance/registry/oracles.toml (mujoco-c-f64 3.2.7)
#   - macOS arm64:  verified libmujoco.3.2.7.dylib from PyPI mujoco==3.2.7 cp312 arm64 wheel
LINUX_X86_64_NATIVE_SHA256="848a26ad3daccac3a56d7269ac68167ed3497f048223f8720f4e56eb432eb6c6"
DARWIN_ARM64_NATIVE_SHA256="b13a91941b846f886f088d00e934681c6f4fecfb5797f85f2d46a2064f73be99"

usage() {
  cat <<'EOF'
Usage: scripts/admission/mujoco_env.sh <provision|verify|run|benchmark-ledger> [options]

  provision [--lock FILE] [--venv DIR]
  verify    [--venv DIR] [--expected-native-sha256 HEX] [--json]
  run       [--venv DIR] -- <python args...>
  benchmark-ledger [--venv DIR] [--out FILE]
EOF
}

default_native_sha256() {
  local os arch
  os="$(uname -s)"
  arch="$(uname -m)"
  if [ "${os}" = "Linux" ] && [ "${arch}" = "x86_64" ]; then
    printf '%s' "${LINUX_X86_64_NATIVE_SHA256}"
  elif [ "${os}" = "Darwin" ] && [ "${arch}" = "arm64" ]; then
    printf '%s' "${DARWIN_ARM64_NATIVE_SHA256}"
  else
    printf ''
  fi
}

check_venv_path() {
  python3 -I -B - "${ORACLE_ROOT}" "$1" "${REPO_ROOT}" <<'PY'
import sys
from pathlib import Path

root = Path(sys.argv[1]).parent.resolve() / "frob-oracle-venv"
venv, repo = (Path(p).resolve() for p in sys.argv[2:])
if (
    root == venv or not venv.is_relative_to(root)
    or venv.is_relative_to(repo)
    or any((p / ".git").exists() for p in (venv, *venv.parents))
):
    print(f"mujoco_env.sh: venv must be under {root} outside checkouts: {venv}", file=sys.stderr)
    raise SystemExit(3)
PY
}

cmd_provision() {
  local lock_file="${DEFAULT_LOCK}"
  local venv_dir="${DEFAULT_VENV}"
  while [ "$#" -gt 0 ]; do
    case "$1" in
      --lock)
        [ "$#" -ge 2 ] || { usage >&2; exit 2; }
        lock_file="$2"
        shift 2
        ;;
      --venv)
        [ "$#" -ge 2 ] || { usage >&2; exit 2; }
        venv_dir="$2"
        shift 2
        ;;
      *)
        printf 'mujoco_env.sh provision: unknown option: %s\n' "$1" >&2
        exit 2
        ;;
    esac
  done

  if [ ! -f "${lock_file}" ]; then
    printf 'mujoco_env.sh: lockfile missing: %s\n' "${lock_file}" >&2
    exit 3
  fi

  check_venv_path "${venv_dir}"
  # uv can satisfy a request from already installed packages without
  # checking any wheel bytes. Check the supplied lock even on a warm run.
  if [ -x "${venv_dir}/bin/python" ] && ! cmp -s "${DEFAULT_LOCK}" "${lock_file}"; then
    printf 'mujoco_env.sh: supplied wheel hashes differ from requirements-oracle.lock\n' >&2
    exit 3
  fi

  mkdir -p "$(dirname "${venv_dir}")"
  if command -v uv >/dev/null 2>&1; then
    if [ ! -e "${venv_dir}" ]; then
      uv venv --python 3.12 "${venv_dir}" >&2
    fi
    if [ ! -f "${venv_dir}/pyvenv.cfg" ] || [ ! -x "${venv_dir}/bin/python" ]; then
      printf 'mujoco_env.sh: not a Python virtual environment: %s\n' "${venv_dir}" >&2
      exit 3
    fi
    "${venv_dir}/bin/python" -I -B - "${venv_dir}" <<'PY'
import sys
from pathlib import Path

if (sys.version_info[:2] != (3, 12) or sys.prefix == sys.base_prefix
        or Path(sys.prefix).resolve() != Path(sys.argv[1]).resolve()):
    print("mujoco_env.sh: expected an isolated Python 3.12 venv", file=sys.stderr)
    raise SystemExit(3)
PY
    uv pip install \
      --python "${venv_dir}/bin/python" \
      --link-mode=copy \
      --require-hashes \
      --only-binary=:all: \
      -r "${lock_file}" >&2
  else
    printf 'mujoco_env.sh: uv is required for hermetic Python 3.12 + hash-verified MuJoCo provisioning\n' >&2
    exit 3
  fi

  cmd_verify --venv "${venv_dir}"
}

cmd_verify() {
  local venv_dir="${DEFAULT_VENV}"
  local expected_sha=""
  local json_out="0"
  while [ "$#" -gt 0 ]; do
    case "$1" in
      --venv)
        [ "$#" -ge 2 ] || { usage >&2; exit 2; }
        venv_dir="$2"
        shift 2
        ;;
      --expected-native-sha256)
        [ "$#" -ge 2 ] || { usage >&2; exit 2; }
        expected_sha="$2"
        shift 2
        ;;
      --json)
        json_out="1"
        shift
        ;;
      *)
        printf 'mujoco_env.sh verify: unknown option: %s\n' "$1" >&2
        exit 2
        ;;
    esac
  done

  check_venv_path "${venv_dir}"
  if [ -z "${expected_sha}" ]; then
    expected_sha="$(default_native_sha256)"
  fi
  if [ -z "${expected_sha}" ]; then
    printf 'mujoco_env.sh: no native SHA-256 pin for this platform\n' >&2
    exit 3
  fi

  local py="${venv_dir}/bin/python"
  if [ ! -x "${py}" ]; then
    printf 'mujoco_env.sh: oracle venv python absent at %s (run provision first)\n' "${py}" >&2
    exit 3
  fi

  "${py}" -I -B - "${expected_sha}" "${json_out}" "${venv_dir}" "${DEFAULT_LOCK}" <<'PY'
import hashlib
import importlib.metadata
import json
import platform
import sys
from pathlib import Path

expected_sha = sys.argv[1]
json_out = sys.argv[2] == "1"
venv = Path(sys.argv[3]).resolve()
if (sys.version_info[:2] != (3, 12) or sys.prefix == sys.base_prefix
        or Path(sys.prefix).resolve() != venv):
    print("mujoco_env verify FAIL: expected an isolated Python 3.12 venv", file=sys.stderr)
    raise SystemExit(3)
pins = dict(
    line.split()[0].split("==")
    for line in Path(sys.argv[4]).read_text().splitlines()
    if line and line[0] not in " #"
)
for package in sorted(pins, key=lambda name: name != "mujoco"):
    version = pins[package]
    try:
        dist = importlib.metadata.distribution(package)
    except importlib.metadata.PackageNotFoundError:
        print(f"mujoco_env verify FAIL: missing {package}=={version}", file=sys.stderr)
        raise SystemExit(3)
    if dist.version != version or not Path(dist.locate_file("")).resolve().is_relative_to(venv):
        print(f"mujoco_env verify FAIL: expected {package}=={version} in {venv}", file=sys.stderr)
        raise SystemExit(3)

try:
    import mujoco
    import numpy as np
except ImportError as exc:
    print(f"mujoco_env verify FAIL: missing required package: {exc}", file=sys.stderr)
    raise SystemExit(3)

ver = mujoco.mj_versionString()
if ver != "3.2.7" or mujoco.__version__ != "3.2.7":
    print(
        f"mujoco_env verify FAIL: expected MuJoCo 3.2.7, got native={ver} bindings={mujoco.__version__}",
        file=sys.stderr,
    )
    raise SystemExit(3)

# Verify f64 precision on a minimal valid model.
model = mujoco.MjModel.from_xml_string(
    '<mujoco><worldbody><body><joint type="hinge"/><geom type="sphere" size="0.1"/></body></worldbody></mujoco>'
)
data = mujoco.MjData(model)
if str(data.qpos.dtype) != "float64" or str(data.qacc.dtype) != "float64":
    print(
        f"mujoco_env verify FAIL: non-f64 precision qpos={data.qpos.dtype} qacc={data.qacc.dtype}",
        file=sys.stderr,
    )
    raise SystemExit(3)

root = Path(mujoco.__file__).parent
cands = [
    root / f"libmujoco.so.{ver}",
    root / f"libmujoco.{ver}.dylib",
    root / "mujoco.framework/Versions/A/mujoco",
    root / "mujoco.dll",
]
lib = next((p for p in cands if p.is_file()), None)
if lib is None:
    print("mujoco_env verify FAIL: native MuJoCo shared library not found", file=sys.stderr)
    raise SystemExit(3)

actual_sha = hashlib.sha256(lib.read_bytes()).hexdigest()
if actual_sha != expected_sha:
    print(
        f"mujoco_env verify FAIL: native SHA-256 mismatch expected={expected_sha} actual={actual_sha}",
        file=sys.stderr,
    )
    raise SystemExit(3)

info = {
    "schema": "frob.oracle-env/1",
    "mujoco_version": ver,
    "numpy_version": np.__version__,
    "precision": str(data.qpos.dtype),
    "native_library": str(lib),
    "native_sha256": actual_sha,
    "native_sha256_verified": bool(expected_sha),
    "platform": f"{platform.system()}-{platform.machine()}",
    "python_version": platform.python_version(),
    "ok": True,
}
if json_out:
    print(json.dumps(info, indent=2, sort_keys=True))
else:
    print(
        f"mujoco_env OK: mujoco={ver} numpy={np.__version__} dtype={data.qpos.dtype} "
        f"sha256={actual_sha[:16]}... ({info['platform']})"
    )
PY
}

cmd_run() {
  local venv_dir="${DEFAULT_VENV}"
  while [ "$#" -gt 0 ]; do
    case "$1" in
      --venv)
        [ "$#" -ge 2 ] || { usage >&2; exit 2; }
        venv_dir="$2"
        shift 2
        ;;
      --)
        shift
        break
        ;;
      *)
        break
        ;;
    esac
  done
  if [ "$#" -eq 0 ]; then
    printf 'mujoco_env.sh run: missing python arguments after --\n' >&2
    exit 2
  fi
  cmd_verify --venv "${venv_dir}" >&2
  exec "${venv_dir}/bin/python" -I -B "$@"
}

cmd_benchmark_ledger() {
  local venv_dir="${DEFAULT_VENV}"
  local out_file=""
  while [ "$#" -gt 0 ]; do
    case "$1" in
      --venv)
        [ "$#" -ge 2 ] || { usage >&2; exit 2; }
        venv_dir="$2"
        shift 2
        ;;
      --out)
        [ "$#" -ge 2 ] || { usage >&2; exit 2; }
        out_file="$2"
        shift 2
        ;;
      *)
        printf 'mujoco_env.sh benchmark-ledger: unknown option: %s\n' "$1" >&2
        exit 2
        ;;
    esac
  done

  cmd_verify --venv "${venv_dir}" >&2
  "${venv_dir}/bin/python" -I -B - "${REPO_ROOT}" "${out_file}" <<'PY'
import datetime
import hashlib
import json
import os
import platform
import socket
import sys
import time
from pathlib import Path

import mujoco
import numpy as np

repo_root = Path(sys.argv[1])
out_path_arg = sys.argv[2]

sys.path.insert(0, str(repo_root / "scripts/admission"))
sys.path.insert(0, str(repo_root / "tools/oracle/mujoco-c-f64"))
import capture_fd  # noqa: E402
import capture_fk  # noqa: E402
import check_robot_dynamics as check  # noqa: E402
from sample_configs import sample  # noqa: E402

MODEL = """<mujoco>
  <compiler angle="radian"/>
  <worldbody>
    <body name="base">
      <freejoint name="floating"/>
      <geom type="box" size=".15 .3 .25" pos=".1 -.02 .1"/>
      <body name="elbow" pos=".13 .2 -.2" euler=".2 .6 -.12">
        <joint name="slider" type="slide" ref=".3" springref="-.1" stiffness="2"
               damping=".09" armature=".12" axis="1 2 3" limited="true" range=".1 .6"/>
        <joint name="pin" type="hinge" axis="-1 2 1" pos=".02 -.05 .01" ref=".15"
               springref=".25" stiffness="4" damping=".1"/>
        <geom type="box" size=".22 .04 .12" pos=".06 .08 -.11" euler=".23 .45 .31"/>
        <body name="last" pos=".3 .12 .014" euler=".03 -.1 .2">
          <joint name="socket" type="ball" pos=".13 -.08 .04" damping=".07" armature=".03"/>
          <geom type="ellipsoid" size=".24 .04 .03" pos=".19 .08 .06"/>
        </body>
      </body>
    </body>
  </worldbody>
</mujoco>"""

t_compile_0 = time.perf_counter()
model = mujoco.MjModel.from_xml_string(MODEL)
capture_fd.layout(model)
data = mujoco.MjData(model)
t_compile_ms = round((time.perf_counter() - t_compile_0) * 1000.0, 3)

n_states = 301
states = sample(model, n_states, 71, np.full(model.nv, 3.0), np.full(model.nv, 6.0))

# Warm-up 10 states
for s in states[:10]:
    capture_fk.poses(model, data, s)
    capture_fd.accelerations(model, data, s)

t_fk_0 = time.perf_counter()
fk = np.array([capture_fk.poses(model, data, s).ravel() for s in states]).reshape(n_states, -1, 7)
t_fk_ms = round((time.perf_counter() - t_fk_0) * 1000.0, 3)

t_fd_0 = time.perf_counter()
fd = np.array([capture_fd.accelerations(model, data, s).copy() for s in states])
t_fd_ms = round((time.perf_counter() - t_fd_0) * 1000.0, 3)

t_chk_0 = time.perf_counter()
cmp_res = check.compare(model, states, fk, fd)
t_chk_ms = round((time.perf_counter() - t_chk_0) * 1000.0, 3)

ver = mujoco.mj_versionString()
root = Path(mujoco.__file__).parent
lib = next(
    p
    for p in (
        root / f"libmujoco.so.{ver}",
        root / f"libmujoco.{ver}.dylib",
        root / "mujoco.framework/Versions/A/mujoco",
    )
    if p.is_file()
)

ledger = {
    "schema": "frob.incumbent-phase-ledger/1",
    "provenance": "development-oracle",
    "supports_milestone_gate": False,
    "ts_utc": datetime.datetime.now(datetime.timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ"),
    "disclosure_s36_7": {
        "host": socket.gethostname(),
        "os": platform.system(),
        "arch": platform.machine(),
        "cpu_count": os.cpu_count() or 1,
        "python_version": platform.python_version(),
        "oracle_engine": "mujoco-c-f64",
        "oracle_version": ver,
        "numpy_version": np.__version__,
        "native_sha256": hashlib.sha256(lib.read_bytes()).hexdigest(),
        "precision": str(data.qpos.dtype),
        "clock_source": "time.perf_counter (monotonic high-resolution)",
        "envelope_class": "E0",
        "warm_cache_iters": 10,
    },
    "workload": {
        "name": "nonplanar_free_base_slider_hinge_ball",
        "n_states": n_states,
        "nq": int(model.nq),
        "nv": int(model.nv),
        "nbody": int(model.nbody),
    },
    "phases_ms": {
        "compile_xml_ms": t_compile_ms,
        "fk_batch_ms": t_fk_ms,
        "fd_batch_ms": t_fd_ms,
        "independent_reconstruct_check_ms": t_chk_ms,
    },
    "throughput": {
        "fk_states_per_s": round(n_states / max(t_fk_ms / 1000.0, 1e-9), 1),
        "fd_states_per_s": round(n_states / max(t_fd_ms / 1000.0, 1e-9), 1),
    },
    "dynamics_check_passed": bool(cmp_res["passed"]),
    "max_force_err_scaled": float(cmp_res["maxima"]["generalized_force_scaled"]["error"]),
    "max_acc_err_scaled": float(cmp_res["maxima"]["acceleration_scaled"]["error"]),
}
encoded = json.dumps(ledger, indent=2, sort_keys=True)
if out_path_arg:
    p = Path(out_path_arg)
    p.parent.mkdir(parents=True, exist_ok=True)
    p.write_text(encoded + "\n", encoding="utf-8")
print(encoded)
if not cmp_res["passed"]:
    raise SystemExit(1)
PY
}

if [ "$#" -lt 1 ]; then
  usage >&2
  exit 2
fi

SUBCMD="$1"
shift
case "${SUBCMD}" in
  provision)
    cmd_provision "$@"
    ;;
  verify)
    cmd_verify "$@"
    ;;
  run)
    cmd_run "$@"
    ;;
  benchmark-ledger)
    cmd_benchmark_ledger "$@"
    ;;
  -h|--help)
    usage
    exit 0
    ;;
  *)
    printf 'mujoco_env.sh: unknown subcommand: %s\n' "${SUBCMD}" >&2
    usage >&2
    exit 2
    ;;
esac
