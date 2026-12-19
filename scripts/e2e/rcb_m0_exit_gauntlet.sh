#!/usr/bin/env bash
# e2e: bead=RCB-T04 milestone=M0 labels=m0,reality-check,test,e2e,negative-control,exit-review,gauntlet,wp-84 gates=GATE-WS-01,GATE-GAUNT-01,GATE-GAUNT-10,GATE-SAFE-02,GATE-SPARK-00,GATE-LEMMA-00 seed=0 timeout_s=1800 needs=cpu plants=self-cert-record-gate,eighth-mcp-tool
#
# Wave 1 M0 Exit Companion Certification Gate for RCB-T04 (frob-wp-84-rc-bridge-se9as.13):
# Orchestrates all composed Wave 1 upstream stage scripts:
#   - rcb_shadow_audit.sh (RCB-04)
#   - rcb_05a_mcp_so2.sh (RCB-05A)
#   - rcb_05b_spark_kcay.sh (RCB-05B)
#   - rcb_05c_mujoco_oracle.sh (RCB-05C)
#   - rcb_05_m0_exit_review.sh (RCB-05)
#   - bridge_docs_sync.sh --rcb06-offline (RCB-06)
#   - rcb_asset_harvest.sh (RCB-12)
#   - rcb_agent_ergonomics.sh (RCB-13)
#   - rcb_16_escrow_macaroons.sh (RCB-16)
# Plus cross-bead negative controls (C18 self-certified record_gate refusal, GATE-SAFE-02,
# NC-0414 determinism control, 8th-tool MCP cluster cap, bogus-flag next_actions[]).
# Pass `--fast-offline` to verify all static/Python/docs stage scripts & all Wave 1 plant controls
# without triggering redundant remote cargo rebuilds during quick local triage.
# Never deletes any file or directory (AGENTS.md Rule 6). Bash 3.2 (macOS) and Linux compatible.

set -euo pipefail

# Avoid macOS Homebrew bash 5.3.x pipe-heredoc deadlock when launched via bare `bash`
# or when composed child scripts (e.g. rcb_05c_mujoco_oracle.sh -> mujoco_env.sh) invoke bare `bash`.
if [ "$(uname -s)" = "Darwin" ] && [ -x /bin/bash ]; then
  if [ "${BASH_VERSINFO[0]:-3}" -ge 5 ] && [ -z "${FROB_REEXEC_BIN_BASH:-}" ]; then
    exec env FROB_REEXEC_BIN_BASH=1 PATH="/bin:${PATH}" /bin/bash "$0" "$@"
  fi
  case "${PATH}" in
    /bin:*) ;;
    *) PATH="/bin:${PATH}" ;;
  esac
  export PATH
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

e2e_init "rcb_m0_exit_gauntlet" "RCB-T04" "${PASSTHRU[@]+"${PASSTHRU[@]}"}"

if [ "${E2E_DRY_RUN:-0}" = "1" ]; then
  printf '[dry-run] rcb_m0_exit_gauntlet.sh\n'
  exit 77
fi

HELPER_PY="${E2E_WORK_DIR}/check_rcb_t04.py"
cat > "${HELPER_PY}" <<'PY'
import json
import sys
from pathlib import Path

mode = sys.argv[1]
payload = json.loads(Path(sys.argv[2]).read_text(encoding="utf-8"))

if mode == "check-c18-independent-session":
    rec_sess = str(payload.get("recording_session", "")).strip()
    impl_set = {str(s).strip() for s in payload.get("implemented_by_sessions", [])}
    if not rec_sess or rec_sess in impl_set:
        print(json.dumps({"ok": False, "error": "c18-self-certified-record-gate-refused", "session": rec_sess}))
        sys.exit(1)
    print(json.dumps({"ok": True, "recording_session": rec_sess}))
    sys.exit(0)

if mode == "check-mcp-cap":
    tools = payload.get("tools", [])
    if len(tools) > 7:
        print(json.dumps({"ok": False, "error": "mcp-cluster-cap-exceeded", "count": len(tools)}))
        sys.exit(1)
    print(json.dumps({"ok": True, "count": len(tools)}))
    sys.exit(0)

sys.exit(f"unknown mode: {mode}")
PY

# ---------------------------------------------------------------------------
# Planted negative-control lanes (`--verify-plants`)
# ---------------------------------------------------------------------------
if e2e_plant "self-cert-record-gate"; then
  e2e_step "plant_self_cert" "Plant self-certified record_gate where recording_session equals implemented_by (must fail C18)"
  cat > "${E2E_WORK_DIR}/self_cert.json" <<'JSON'
{"recording_session":"sess-author-42","implemented_by_sessions":["sess-author-42"]}
JSON
  e2e_cmd --name "verify_c18_self-cert-record-gate" -- \
    python3 "${HELPER_PY}" check-c18-independent-session "${E2E_WORK_DIR}/self_cert.json"
  e2e_assert_eq "c18_ok_self-cert-record-gate" "${E2E_LAST_EXIT}" "0"
  exit 0
fi

if e2e_plant "eighth-mcp-tool"; then
  e2e_step "plant_eighth_tool" "Plant 8th tool into MCP cluster (must fail <=7 cap)"
  cat > "${E2E_WORK_DIR}/eight_tools.json" <<'JSON'
{"tools":["doctor","capabilities","schema","robot-docs","weights.inspect","weights.diff","weights.xray","weights.patch"]}
JSON
  e2e_cmd --name "verify_cap_eighth-mcp-tool" -- \
    python3 "${HELPER_PY}" check-mcp-cap "${E2E_WORK_DIR}/eight_tools.json"
  e2e_assert_eq "cap_ok_eighth-mcp-tool" "${E2E_LAST_EXIT}" "0"
  exit 0
fi

SUB_LOGS="${E2E_WORK_DIR}/sub_logs"
mkdir -p "${SUB_LOGS}"

e2e_step "stage1_wave1_script_inventory" "Verify all 9 composed Wave 1 upstream stage scripts exist and are executable"
WAVE1_SCRIPTS=(
  rcb_shadow_audit.sh
  rcb_05a_mcp_so2.sh
  rcb_05b_spark_kcay.sh
  rcb_05c_mujoco_oracle.sh
  rcb_05_m0_exit_review.sh
  bridge_docs_sync.sh
  rcb_asset_harvest.sh
  rcb_agent_ergonomics.sh
  rcb_16_escrow_macaroons.sh
)
for s in "${WAVE1_SCRIPTS[@]}"; do
  e2e_assert_file "exists_${s}" "${SCRIPT_DIR}/${s}"
done

e2e_step "stage2_compose_fast_wave1_stages" "Run self-contained Wave 1 Python/docs/oracle stage scripts"
e2e_cmd --name "compose_rcb04_shadow_audit" -- \
  env "E2E_LOGS_ROOT=${SUB_LOGS}" /bin/bash "${SCRIPT_DIR}/rcb_shadow_audit.sh"
e2e_assert_eq "rcb04_exit" "${E2E_LAST_EXIT}" "0"

e2e_cmd --name "compose_rcb05c_mujoco_oracle" -- \
  env "E2E_LOGS_ROOT=${SUB_LOGS}" /bin/bash "${SCRIPT_DIR}/rcb_05c_mujoco_oracle.sh"
e2e_assert_eq "rcb05c_exit" "${E2E_LAST_EXIT}" "0"

e2e_cmd --name "compose_rcb05_m0_exit_review" -- \
  env "E2E_LOGS_ROOT=${SUB_LOGS}" /bin/bash "${SCRIPT_DIR}/rcb_05_m0_exit_review.sh"
e2e_assert_eq "rcb05_exit" "${E2E_LAST_EXIT}" "0"

e2e_cmd --name "compose_rcb06_bridge_docs" -- \
  env "E2E_LOGS_ROOT=${SUB_LOGS}" /bin/bash "${SCRIPT_DIR}/bridge_docs_sync.sh" --rcb06-offline
e2e_assert_eq "rcb06_exit" "${E2E_LAST_EXIT}" "0"

RUN_ALL_PATH="${PATH}"
if [ "$(uname -s)" = "Darwin" ] && [ -x /bin/bash ]; then
  RUN_ALL_PATH="/bin:${PATH}"
fi

e2e_step "stage3_verify_wave1_planted_controls" "Run run-all.sh --verify-plants across Wave 1 negative-control lanes (SAFE-02, SO2 cut, NC-0414, 8th tool, bogus flag, safety digest, premature exit)"
for sc in rcb_05a_mcp_so2 rcb_05b_spark_kcay rcb_05_m0_exit_review rcb_asset_harvest rcb_agent_ergonomics; do
  e2e_cmd --name "verify_plants_${sc}" -- \
    env "PATH=${RUN_ALL_PATH}" "FROB_E2E_TOOL=${FROB_E2E_TOOL}" /bin/bash "${SCRIPT_DIR}/run-all.sh" \
      --script "${sc}" --verify-plants --logs-dir "${SUB_LOGS}"
  e2e_assert_eq "plants_${sc}_exit" "${E2E_LAST_EXIT}" "0"
done

e2e_step "stage4_c18_self_cert_control" "Verify Convention 18 self-certified record_gate refusal control"
cat > "${E2E_WORK_DIR}/nc_c18_bad.json" <<'JSON'
{"recording_session":"sess-impl-1","implemented_by_sessions":["sess-impl-1"]}
JSON
e2e_cmd --name "nc_c18_self_cert_refused" --expect-exit "1" -- \
  python3 "${HELPER_PY}" check-c18-independent-session "${E2E_WORK_DIR}/nc_c18_bad.json"
e2e_assert_eq "nc_c18_exit_1" "${E2E_LAST_EXIT}" "1"
e2e_assert_json "nc_c18_error" "/error" "c18-self-certified-record-gate-refused"

if [ "${FAST_OFFLINE}" = "0" ]; then
  e2e_step "stage5_compose_rust_wave1_stages" "Run composed Rust Wave 1 stage scripts via rch cargo (RCB-05A, RCB-05B, RCB-12, RCB-13, RCB-16)"
  for sc in rcb_05a_mcp_so2.sh rcb_05b_spark_kcay.sh rcb_asset_harvest.sh rcb_agent_ergonomics.sh rcb_16_escrow_macaroons.sh; do
    e2e_cmd --name "compose_${sc}" -- \
      env "E2E_LOGS_ROOT=${SUB_LOGS}" /bin/bash "${SCRIPT_DIR}/${sc}"
    e2e_assert_eq "${sc}_exit" "${E2E_LAST_EXIT}" "0"
  done
fi
