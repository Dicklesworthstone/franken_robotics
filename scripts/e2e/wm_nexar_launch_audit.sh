#!/usr/bin/env bash
# e2e: bead=UWM-02 milestone=M0 labels=m0,worldmodel,frob-worldmodel,nexar,frontier seed=0 timeout_s=300 needs=cpu
#
# Verifies the Nexar 1B launch-day audit pipeline: Track-A frob.wm.ipc/1 worker protocol,
# 12-scenario Euro NCAP/split-mu suite, KA-266 Ackermann + Coulomb friction-circle auditor,
# leak-free clip-grouped SVD/ridge latent prober, Tail Hypothesis T1 Procrustes check,
# privacy-redacted frob.nexar.audit/1 export, and FROB-REF-511..519 refusal fixtures.
# Never deletes any file or directory (AGENTS.md Rule 6).
# Bash 3.2 (macOS) and Linux compatible.

set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
# shellcheck source=scripts/e2e/lib.sh
source "${SCRIPT_DIR}/lib.sh"

e2e_init "wm_nexar_launch_audit" "UWM-02" "$@"

TARGET_DIR="${RCH_TARGET_BASE:-${TMPDIR:-/tmp}}/frob-wm-${E2E_RUN_ID}"
mkdir -p "${TARGET_DIR}"

e2e_step "stage1_worker_ipc_selftest" "Verify Track-A nexar_wm_worker.py frob.wm.ipc/1 protocol"
# e2e_cmd runs its command with a null stdin, so the program is written to a file first.
_py_nexar_worker_synthetic_ipc="${E2E_WORK_DIR}/nexar_worker_synthetic_ipc.py"
cat >"${_py_nexar_worker_synthetic_ipc}" <<'PY'
import json, os, struct, subprocess, sys

repo = sys.argv[1]
work = sys.argv[2]
os.makedirs(work, exist_ok=True)
frames = os.path.join(work, "frames.npy")
out_dir = os.path.join(work, "out")
hdr = "{'descr': '<f8', 'fortran_order': False, 'shape': (16, 4), }"
pad = (64 - ((10 + len(hdr) + 1) % 64)) % 64
hb = (hdr + " " * pad + "\n").encode("ascii")
with open(frames, "wb") as f:
    f.write(b"\x93NUMPY\x01\x00" + struct.pack("<H", len(hb)) + hb + struct.pack("<64d", *([0.5] * 64)))
req = json.dumps({
    "schema": "frob.wm.ipc/1",
    "frames_npy": frames,
    "out_dir": out_dir,
    "seed": 42,
    "tap_layers": ["block_mid", "block_final"],
}).encode("utf-8")
worker = os.path.join(repo, "scripts/workers/nexar_wm_worker.py")
proc = subprocess.run(
    ["python3", worker, "--mode", "synthetic"],
    input=struct.pack("<I", len(req)) + req,
    capture_output=True,
    check=True,
)
rlen = struct.unpack("<I", proc.stdout[:4])[0]
resp = json.loads(proc.stdout[4:4 + rlen].decode("utf-8"))
assert resp["schema"] == "frob.wm.ipc/1"
assert resp["authorization"]["execution_authorized"] is False
assert os.path.isfile(os.path.join(out_dir, "block_mid.npy"))
assert os.path.isfile(os.path.join(out_dir, "block_final.npy"))
print("nexar_wm_worker.py synthetic IPC OK")
PY
e2e_cmd --name "nexar_worker_synthetic_ipc" -- python3 "${_py_nexar_worker_synthetic_ipc}" "${E2E_REPO_ROOT}" "${E2E_WORK_DIR}/wm_ipc"
e2e_assert_eq "nexar_worker_synthetic_ipc_exit" "${E2E_LAST_EXIT}" "0"

e2e_step "stage2_refusal_fixtures" "Verify FROB-REF-511..519 fixtures and 12-scenario suite"
for idx in 511 512 512_absent_fact 513 514 515 516 517 518 518_derived_tensor 519; do
  ok=0
  if [ -f "${E2E_REPO_ROOT}/fixtures/refusals/wm/ref_${idx}.json" ] && \
     [ -f "${E2E_REPO_ROOT}/fixtures/refusals/wm/ref_${idx}.sidecar.toml" ]; then
    ok=1
  fi
  e2e_assert_eq "fixture_wm_${idx}" "${ok}" "1"
done

e2e_step "stage3_frob_worldmodel_tests" "Run frob-core NWM-REF and frob-worldmodel tests"
if [ "${E2E_DRY_RUN:-0}" = "1" ]; then
  e2e_skip "Dry run mode skips remote cargo test execution"
  exit 0
fi

e2e_cmd --name "frob_core_nwm_ref" -- \
  env "CARGO_TARGET_DIR=${TARGET_DIR}" \
  cargo test --offline -j 3 -p frob-core --test refusal_registry_wm
e2e_assert_eq "frob_core_nwm_ref_exit" "${E2E_LAST_EXIT}" "0"

e2e_cmd --name "frob_worldmodel_all_tests" -- \
  env "CARGO_TARGET_DIR=${TARGET_DIR}" \
  cargo test --offline -j 3 -p frob-worldmodel
e2e_assert_eq "frob_worldmodel_all_tests_exit" "${E2E_LAST_EXIT}" "0"
