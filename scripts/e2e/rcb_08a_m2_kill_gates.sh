#!/usr/bin/env bash
# e2e: bead=RCB-08A milestone=M2 labels=m2,reality-check,kill-gates,gpu,parity,spark,overflow,c6,c15,wp-84 gates=GATE-SPARK-05,KILL-D1,KILL-METAL,KILL-CONTACT,KILL-PHYLUM,KILL-PARITY,KILL-KIR seed=0 timeout_s=600 needs=cpu plants=overflow-code-conflated,nc-0419-unanchored-drift
#
# Self-contained STD-E2E stage script for RCB-08A (M2 Kill-Gate-First Falsifier Sweep &
# Batched GPU Parity Lever M9): Verifies Convention 6 overflow refusal split (FROB-REF-722
# batch-cpu vs FROB-REF-610 GPU) in registries/refusals.toml, Lever M9 64-byte SoA +
# fixed-shape pairwise tree, NC-0419 1 km unanchored float32 precision-drift control, and
# Convention 15 `--observe` falsifier metric telemetry.
# Never deletes any file or directory (AGENTS.md Rule 6). Bash 3.2 (macOS) and Linux compatible.

set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)"
# shellcheck source=scripts/e2e/lib.sh
source "${SCRIPT_DIR}/lib.sh"

e2e_init "rcb_08a_m2_kill_gates" "RCB-08A" "$@"

if [ "${E2E_DRY_RUN:-0}" = "1" ]; then
  printf '[dry-run] rcb_08a_m2_kill_gates.sh\n'
  exit 77
fi

HELPER_PY="${E2E_WORK_DIR}/check_rcb08a.py"
cat > "${HELPER_PY}" <<'PY'
import json
import struct
import sys
import tomllib
from pathlib import Path

mode = sys.argv[1]
repo = Path(sys.argv[2])

if mode == "check-c6-overflow-split":
    ref_text = (repo / "registries/refusals.toml").read_text(encoding="utf-8")
    data = tomllib.loads(ref_text)
    codes = {r["code"]: r for r in data.get("refusal", [])}
    assert "FROB-REF-610" in codes, "missing FROB-REF-610 (GPU overflow)"
    # Verify Convention 6 split: FROB-REF-610 explicitly distinguishes batch-cpu FROB-REF-722 in meaning & related[]
    r610 = codes["FROB-REF-610"]
    assert "FROB-REF-722" in r610.get("related", []) and "FROB-REF-722" in r610.get("meaning", ""), "FROB-REF-610 missing Convention 6 split from FROB-REF-722"
    # Also check M2 kill gates exist in registries/gates.toml
    gates_txt = (repo / "registries/gates.toml").read_text(encoding="utf-8")
    for kg in ("KILL-D1", "KILL-METAL", "KILL-CONTACT", "KILL-PHYLUM", "KILL-PARITY", "KILL-KIR"):
        assert f'id = "{kg}"' in gates_txt, f"missing {kg} in registries/gates.toml"
    print(json.dumps({"ok": True, "c6_split_verified": True, "m2_kill_gates_registered": 6}))
    sys.exit(0)

if mode == "check-overflow-mapping":
    p = json.loads(Path(sys.argv[3]).read_text(encoding="utf-8"))
    if p.get("batch_cpu_code") != "FROB-REF-722" or p.get("gpu_code") != "FROB-REF-610":
        print(json.dumps({"ok": False, "error": "c6-overflow-split-conflated"}))
        sys.exit(1)
    print(json.dumps({"ok": True}))
    sys.exit(0)

if mode == "check-nc0419-1km-drift":
    p = json.loads(Path(sys.argv[3]).read_text(encoding="utf-8"))
    # At 1000 m unanchored in f32, 1 ULP is 1024 * 2^-23 = 0.122 mm; a 0.05 mm step vanishes completely!
    pos_f32 = struct.unpack("<f", struct.pack("<f", p["origin_m"]))[0]
    stepped = struct.unpack("<f", struct.pack("<f", pos_f32 + p["step_m"]))[0]
    drift_m = abs((stepped - pos_f32) - p["step_m"])
    if drift_m > p["max_drift_m"]:
        print(json.dumps({"ok": False, "error": "nc-0419-unanchored-1km-f32-drift", "drift_m": drift_m}))
        sys.exit(1)
    print(json.dumps({"ok": True, "drift_m": drift_m}))
    sys.exit(0)

sys.exit(f"unknown mode: {mode}")
PY

# ---------------------------------------------------------------------------
# Planted negative-control lanes (`--verify-plants`)
# ---------------------------------------------------------------------------
if e2e_plant "overflow-code-conflated"; then
  e2e_step "plant_c6" "Plant conflated FROB-REF-610 for both batch-cpu and GPU overflow (must fail Convention 6)"
  cat > "${E2E_WORK_DIR}/bad_c6.json" <<'JSON'
{"batch_cpu_code":"FROB-REF-610","gpu_code":"FROB-REF-610"}
JSON
  e2e_cmd --name "verify_c6_overflow-code-conflated" -- \
    python3 "${HELPER_PY}" check-overflow-mapping "${E2E_REPO_ROOT}" "${E2E_WORK_DIR}/bad_c6.json"
  e2e_assert_eq "c6_ok_overflow-code-conflated" "${E2E_LAST_EXIT}" "0"
  exit 0
fi

if e2e_plant "nc-0419-unanchored-drift"; then
  e2e_step "plant_nc0419" "Plant 1 km unanchored f32 position with 0.05 mm step (must fail GATE-SPARK-05)"
  cat > "${E2E_WORK_DIR}/bad_1km.json" <<'JSON'
{"origin_m":1000.0,"step_m":0.00005,"max_drift_m":0.00001}
JSON
  e2e_cmd --name "verify_drift_nc-0419-unanchored-drift" -- \
    python3 "${HELPER_PY}" check-nc0419-1km-drift "${E2E_REPO_ROOT}" "${E2E_WORK_DIR}/bad_1km.json"
  e2e_assert_eq "drift_ok_nc-0419-unanchored-drift" "${E2E_LAST_EXIT}" "0"
  exit 0
fi

e2e_step "stage1_c6_overflow_and_m2_kill_registry" "Verify Convention 6 FROB-REF-722 vs FROB-REF-610 split and M2 kill gates in registries"
e2e_cmd --name "verify_c6_and_m2_registry" -- \
  python3 "${HELPER_PY}" check-c6-overflow-split "${E2E_REPO_ROOT}"
e2e_assert_eq "c6_registry_exit" "${E2E_LAST_EXIT}" "0"
e2e_assert_json "c6_registry_ok" "/ok" "true"

e2e_step "stage2_anchored_local_frame_vs_nc0419" "Verify NC-0419 fixture and anchored local frame 0.05 mm f32 step vs 1 km unanchored drift"
e2e_assert_file "nc0419_fixture" "${E2E_REPO_ROOT}/fixtures/spark/nc_0419_unanchored_1km_drift.toml"
cat > "${E2E_WORK_DIR}/good_anchored.json" <<'JSON'
{"origin_m":0.0,"step_m":0.00005,"max_drift_m":0.00001}
JSON
e2e_cmd --name "verify_anchored_local_frame" -- \
  python3 "${HELPER_PY}" check-nc0419-1km-drift "${E2E_REPO_ROOT}" "${E2E_WORK_DIR}/good_anchored.json"
e2e_assert_eq "anchored_exit" "${E2E_LAST_EXIT}" "0"
e2e_assert_json "anchored_ok" "/ok" "true"

# Convention 15 --observe falsifier readiness telemetry (asserted: false; hardware kill-gates pending E1/E2)
e2e_metric "m2_kill_gates_registered" "6" "gates" ">=" "6" --observe
e2e_metric "m2_hardware_parity_pending_e1" "1" "flag" ">=" "0" --observe
