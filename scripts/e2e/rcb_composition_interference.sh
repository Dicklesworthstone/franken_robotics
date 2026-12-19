#!/usr/bin/env bash
# e2e: bead=RCB-T10 milestone=M5 labels=m5,reality-check,test,e2e,negative-control,composition,interference,progressive-rollback,legal,wp-84 seed=0 timeout_s=1200 needs=cpu plants=missing-legal-pack,drift-no-rollback
#
# Lever M19 Companion Verification Gate for RCB-T10 (frob-wp-84-rc-bridge-se9as.42):
# Orchestrates all 7 Round 4-5 lever stage scripts (rcb_14..rcb_20), audits the Repro &
# Legal pack (docs/provenance/LEGAL.md), verifies progressive delivery rollback
# (`shadow -> canary -> ramp -> default` rolling back within <= 3 windows on planted drift),
# and exercises all 14 lever negative-control plants via `run-all.sh --verify-plants`.
# Never deletes any file or directory (AGENTS.md Rule 6). Bash 3.2 (macOS) and Linux compatible.

set -euo pipefail

# Avoid macOS Homebrew bash 5.3.x pipe-heredoc deadlock when launched via bare `bash`.
if [ "$(uname -s)" = "Darwin" ] && [ "${BASH_VERSINFO[0]:-3}" -ge 5 ] && [ -x /bin/bash ] && [ -z "${FROB_REEXEC_BIN_BASH:-}" ]; then
  exec env FROB_REEXEC_BIN_BASH=1 /bin/bash "$0" "$@"
fi

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)"
# shellcheck source=scripts/e2e/lib.sh
source "${SCRIPT_DIR}/lib.sh"

FAST_OFFLINE=0
PASSTHRU=()
for arg in "$@"; do
  if [ "$arg" = "--fast-offline" ]; then
    FAST_OFFLINE=1
  else
    PASSTHRU+=("$arg")
  fi
done

e2e_init "rcb_composition_interference" "RCB-T10" "${PASSTHRU[@]+"${PASSTHRU[@]}"}"

if [ "${E2E_DRY_RUN:-0}" = "1" ]; then
  printf '[dry-run] rcb_composition_interference.sh\n'
  exit 77
fi

HELPER_PY="${E2E_WORK_DIR}/check_rcb_t10.py"
cat > "${HELPER_PY}" <<'PY'
import json
import sys
from pathlib import Path

mode = sys.argv[1]
repo = Path(sys.argv[2])

if mode == "check-legal-pack":
    legal_path = Path(sys.argv[3])
    if not legal_path.is_file():
        print(json.dumps({"ok": False, "error": "missing-legal-md"}))
        sys.exit(1)
    txt = legal_path.read_text(encoding="utf-8")
    for tok in ("RFC 6330", "M1", "M10", "M11", "M15", "M17", "M18", "MIT"):
        if tok not in txt:
            print(json.dumps({"ok": False, "error": "incomplete-legal-pack", "missing": tok}))
            sys.exit(1)
    print(json.dumps({"ok": True}))
    sys.exit(0)

if mode == "check-progressive-rollback":
    # Simulate shadow -> canary -> ramp -> default with a drift spike at window 2
    p = json.loads(Path(sys.argv[3]).read_text(encoding="utf-8"))
    windows = p.get("drift_windows", [])
    threshold = p.get("drift_threshold", 0.15)
    stage = "shadow"
    rolled_back_at = None
    for idx, d in enumerate(windows, start=1):
        if d > threshold:
            rolled_back_at = idx
            stage = "rolled-back-to-safe-default"
            break
        stage = {"shadow": "canary", "canary": "ramp", "ramp": "default"}.get(stage, "default")
    if p.get("expect_rollback", True):
        if rolled_back_at is None or rolled_back_at > 3 or stage != "rolled-back-to-safe-default":
            print(json.dumps({"ok": False, "error": "drift-failed-to-rollback-within-3-windows", "stage": stage, "rolled_back_at": rolled_back_at}))
            sys.exit(1)
    print(json.dumps({"ok": True, "stage": stage, "rolled_back_at": rolled_back_at}))
    sys.exit(0)

sys.exit(f"unknown mode: {mode}")
PY

# ---------------------------------------------------------------------------
# Planted negative-control lanes (`--verify-plants`)
# ---------------------------------------------------------------------------
if e2e_plant "missing-legal-pack"; then
  e2e_step "plant_missing_legal_pack" "Point legal pack check at missing scratch file (must fail)"
  e2e_cmd --name "verify_pack_missing-legal-pack" -- \
    python3 "${HELPER_PY}" check-legal-pack "${E2E_REPO_ROOT}" "${E2E_WORK_DIR}/missing_LEGAL.md"
  e2e_assert_eq "pack_ok_missing-legal-pack" "${E2E_LAST_EXIT}" "0"
  exit 0
fi

if e2e_plant "drift-no-rollback"; then
  e2e_step "plant_drift_no_rollback" "Plant drift spike remaining below absurd threshold 100.0 so rollback never fires (must fail)"
  cat > "${E2E_WORK_DIR}/bad_roll.json" <<'JSON'
{"drift_windows":[0.02, 0.45, 0.60, 0.80],"drift_threshold":100.0,"expect_rollback":true}
JSON
  e2e_cmd --name "verify_rollback_drift-no-rollback" -- \
    python3 "${HELPER_PY}" check-progressive-rollback "${E2E_REPO_ROOT}" "${E2E_WORK_DIR}/bad_roll.json"
  e2e_assert_eq "rollback_ok_drift-no-rollback" "${E2E_LAST_EXIT}" "0"
  exit 0
fi

SUB_LOGS="${E2E_WORK_DIR}/sub_logs"
mkdir -p "${SUB_LOGS}"

e2e_step "stage1_inventory_all_7_lever_scripts" "Verify all 7 Round 4-5 lever stage scripts (rcb_14..rcb_20) and LEGAL.md exist"
LEVER_SCRIPTS=(
  rcb_14_artifact_graph_voi.sh
  rcb_15_sos_cbf_dro.sh
  rcb_16_escrow_macaroons.sh
  rcb_17_mondrian_crc.sh
  rcb_18_ldfi_roughpath_fdr.sh
  rcb_19_orbit_schrodinger.sh
  rcb_20_raptorq_por.sh
)
for s in "${LEVER_SCRIPTS[@]}"; do
  e2e_assert_file "exists_${s}" "${SCRIPT_DIR}/${s}"
done

e2e_assert_file "composition_interference_test" "${E2E_REPO_ROOT}/crates/frob-conformance/tests/composition_interference.rs"

e2e_cmd --name "verify_legal_pack" -- \
  python3 "${HELPER_PY}" check-legal-pack "${E2E_REPO_ROOT}" "${E2E_REPO_ROOT}/docs/provenance/LEGAL.md"
e2e_assert_eq "legal_pack_exit" "${E2E_LAST_EXIT}" "0"
e2e_assert_json "legal_pack_ok" "/ok" "true"

RUN_ALL_PATH="${PATH}"
if [ "$(uname -s)" = "Darwin" ] && [ -x /bin/bash ]; then
  RUN_ALL_PATH="/bin:${PATH}"
fi

e2e_step "stage2_verify_all_lever_plants" "Run run-all.sh --verify-plants across all 7 lever scripts rcb_14..rcb_20 (14 planted negative controls)"
for sc in rcb_14_artifact_graph_voi rcb_15_sos_cbf_dro rcb_16_escrow_macaroons rcb_17_mondrian_crc rcb_18_ldfi_roughpath_fdr rcb_19_orbit_schrodinger rcb_20_raptorq_por; do
  e2e_cmd --name "verify_plants_${sc}" -- \
    env "PATH=${RUN_ALL_PATH}" "FROB_E2E_TOOL=${FROB_E2E_TOOL}" /bin/bash "${SCRIPT_DIR}/run-all.sh" \
      --script "${sc}" --verify-plants --logs-dir "${SUB_LOGS}"
  e2e_assert_eq "plants_${sc}_exit" "${E2E_LAST_EXIT}" "0"
done

e2e_step "stage3_progressive_delivery_rollback_check" "Verify shadow->canary->ramp->default automatically rolls back within <=3 windows on planted drift spike"
cat > "${E2E_WORK_DIR}/good_roll.json" <<'JSON'
{"drift_windows":[0.02, 0.45, 0.60],"drift_threshold":0.15,"expect_rollback":true}
JSON
e2e_cmd --name "verify_progressive_rollback" -- \
  python3 "${HELPER_PY}" check-progressive-rollback "${E2E_REPO_ROOT}" "${E2E_WORK_DIR}/good_roll.json"
e2e_assert_eq "rollback_exit" "${E2E_LAST_EXIT}" "0"
e2e_assert_json "rollback_ok" "/ok" "true"
e2e_assert_json "rollback_window" "/rolled_back_at" "2"

if [ "${FAST_OFFLINE}" = "0" ]; then
  TARGET_DIR="${FROB_E2E_CARGO_TARGET_DIR:-${RCH_TARGET_BASE:-${E2E_WORK_DIR}}/frob-rcbt10-${E2E_RUN_ID}}"
  mkdir -p "${TARGET_DIR}"
  e2e_step "stage4_compose_all_7_lever_full_suites" "Run composition_interference Rust suite and full suites for rcb_14..rcb_20"
  e2e_cmd --name "cargo_test_composition_interference" -- \
    env "CARGO_TARGET_DIR=${TARGET_DIR}" \
    cargo test --offline --config profile.dev.debug=0 --config profile.test.debug=0 -j 1 --manifest-path "${E2E_REPO_ROOT}/Cargo.toml" -p frob-conformance --test composition_interference
  e2e_assert_eq "composition_interference_exit" "${E2E_LAST_EXIT}" "0"
  for s in "${LEVER_SCRIPTS[@]}"; do
    e2e_cmd --name "compose_${s}" -- \
      env "E2E_LOGS_ROOT=${SUB_LOGS}" /bin/bash "${SCRIPT_DIR}/${s}"
    e2e_assert_eq "${s}_exit" "${E2E_LAST_EXIT}" "0"
  done
fi
