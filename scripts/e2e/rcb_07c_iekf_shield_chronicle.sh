#!/usr/bin/env bash
# e2e: bead=RCB-07C milestone=M1 labels=m1,reality-check,control,iekf,shield,galois,chronicle,hindsight,alien-math,solid,wp-84 gates=GATE-CHRON-03 seed=0 timeout_s=600 needs=cpu plants=unshielded-proposed-torque,nis-slip-unrejected
#
# Self-contained STD-E2E stage script for RCB-07C (M1 Track C: Galois-connection
# Proposed<TorqueCmd> -> Checked<TorqueCmd> sealed typestate, SE2(3) IEKF chi^2 NIS
# foot-slip rejection with KinematicDegraded fallback, Persistent Union-Find fork rollback,
# and Hindsight ring buffer telemetry).
# Never deletes any file or directory (AGENTS.md Rule 6). Bash 3.2 (macOS) and Linux compatible.

set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)"
# shellcheck source=scripts/e2e/lib.sh
source "${SCRIPT_DIR}/lib.sh"

e2e_init "rcb_07c_iekf_shield_chronicle" "RCB-07C" "$@"

if [ "${E2E_DRY_RUN:-0}" = "1" ]; then
  printf '[dry-run] rcb_07c_iekf_shield_chronicle.sh\n'
  exit 77
fi

HELPER_PY="${E2E_WORK_DIR}/check_rcb07c.py"
cat > "${HELPER_PY}" <<'PY'
import json
import sys
from pathlib import Path

mode = sys.argv[1]
repo = Path(sys.argv[2])

if mode == "check-galois-contracts":
    src = (repo / "crates/frob-core/src/m1_contracts.rs").read_text(encoding="utf-8")
    for sym in ("struct Proposed", "struct Checked", "struct ShieldGate", "compile_fail", "struct RunTraceHeader", "struct EnergyHeader"):
        assert sym in src, f"missing `{sym}` in m1_contracts.rs"
    # Verify HindsightRing and PersistentUnionFind live in Layer-0 frob-core
    hs = (repo / "crates/frob-core/src/hindsight.rs").read_text(encoding="utf-8")
    for sym in ("pub struct HindsightRing", "pub struct PersistentUnionFind", "pub fn rollback"):
        assert sym in hs, f"missing `{sym}` in hindsight.rs"
    print(json.dumps({"ok": True, "galois_sealed": True, "puf_and_hindsight": True}))
    sys.exit(0)

if mode == "check-shield-bypass":
    p = json.loads(Path(sys.argv[3]).read_text(encoding="utf-8"))
    if p.get("sent_proposed_directly_to_actuator", False):
        print(json.dumps({"ok": False, "error": "galois-shield-bypass-unshielded-torque"}))
        sys.exit(1)
    print(json.dumps({"ok": True}))
    sys.exit(0)

if mode == "check-nis-slip":
    p = json.loads(Path(sys.argv[3]).read_text(encoding="utf-8"))
    # chi^2(3, 0.99) = 11.345; foot-slip innovation NIS >> 11.345 MUST reject measurement and enter KinematicDegraded
    if p.get("nis", 0.0) > 11.345 and p.get("accepted_contact_update", True):
        print(json.dumps({"ok": False, "error": "chi2-nis-foot-slip-not-rejected"}))
        sys.exit(1)
    print(json.dumps({"ok": True}))
    sys.exit(0)

sys.exit(f"unknown mode: {mode}")
PY

# ---------------------------------------------------------------------------
# Planted negative-control lanes (`--verify-plants`)
# ---------------------------------------------------------------------------
if e2e_plant "unshielded-proposed-torque"; then
  e2e_step "plant_unshielded" "Plant direct actuation of unshielded Proposed<TorqueCmd> (must fail)"
  cat > "${E2E_WORK_DIR}/bad_shield.json" <<'JSON'
{"sent_proposed_directly_to_actuator":true}
JSON
  e2e_cmd --name "verify_shield_unshielded-proposed-torque" -- \
    python3 "${HELPER_PY}" check-shield-bypass "${E2E_REPO_ROOT}" "${E2E_WORK_DIR}/bad_shield.json"
  e2e_assert_eq "shield_ok_unshielded-proposed-torque" "${E2E_LAST_EXIT}" "0"
  exit 0
fi

if e2e_plant "nis-slip-unrejected"; then
  e2e_step "plant_nis_slip" "Plant foot-slip NIS=48.5 > chi2(3,0.99)=11.345 accepted into IEKF update (must fail)"
  cat > "${E2E_WORK_DIR}/bad_nis.json" <<'JSON'
{"nis":48.5,"accepted_contact_update":true}
JSON
  e2e_cmd --name "verify_nis_nis-slip-unrejected" -- \
    python3 "${HELPER_PY}" check-nis-slip "${E2E_REPO_ROOT}" "${E2E_WORK_DIR}/bad_nis.json"
  e2e_assert_eq "nis_ok_nis-slip-unrejected" "${E2E_LAST_EXIT}" "0"
  exit 0
fi

e2e_step "stage1_galois_hindsight_puf_contracts" "Verify Galois Proposed->Checked contract, compile_fail doctest, HindsightRing, and PersistentUnionFind"
e2e_assert_file "m1_contracts" "${E2E_REPO_ROOT}/crates/frob-core/src/m1_contracts.rs"
e2e_assert_file "hindsight_rs" "${E2E_REPO_ROOT}/crates/frob-core/src/hindsight.rs"
e2e_assert_file "chronicle_frontier" "${E2E_REPO_ROOT}/crates/frob-chronicle/src/frontier.rs"

e2e_cmd --name "verify_galois_contracts" -- \
  python3 "${HELPER_PY}" check-galois-contracts "${E2E_REPO_ROOT}"
e2e_assert_eq "galois_contracts_exit" "${E2E_LAST_EXIT}" "0"
e2e_assert_json "galois_contracts_ok" "/ok" "true"
