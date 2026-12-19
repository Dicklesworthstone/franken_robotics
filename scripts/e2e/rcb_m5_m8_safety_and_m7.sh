#!/usr/bin/env bash
# e2e: bead=RCB-T09 milestone=M5 labels=m5,m6,m7,m8,reality-check,test,e2e,negative-control,safety,lean,ground,wp-84 gates=KILL-TOLERANCE,KILL-FARFIELD,KILL-TOPOPT,GATE-LEMMA-02,GATE-LEMMA-05,GATE-GROUND-01 seed=0 timeout_s=900 needs=cpu plants=authorized-true-ast,planted-sorry-bypass
#
# Companion Test & E2E Suite for M5-M8 (RCB-T09, frob-wp-84-rc-bridge-se9as.27):
# Orchestrates all composed M5-M8 upstream stage scripts:
#   - rcb_fired_pilot_fallbacks.sh (RCB-09A)
#   - rcb_09b_lean_capsules.sh (RCB-09B)
#   - rcb_09_m5_m8_foundry_ground_m7.sh (RCB-09)
# Plus verifies their --verify-plants controls (authorized-true-ast, uncalibrated-reality-claim,
# planted-sorry, planted-axiom).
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

e2e_init "rcb_m5_m8_safety_and_m7" "RCB-T09" "${PASSTHRU[@]+"${PASSTHRU[@]}"}"

if [ "${E2E_DRY_RUN:-0}" = "1" ]; then
  printf '[dry-run] rcb_m5_m8_safety_and_m7.sh\n'
  exit 77
fi

# ---------------------------------------------------------------------------
# Planted negative-control lanes (`--verify-plants`)
# ---------------------------------------------------------------------------
if e2e_plant "authorized-true-ast"; then
  e2e_step "plant_auth_true_t09" "Delegate planted authorized-true-ast check (must fail)"
  e2e_cmd --name "delegate_authorized-true-ast" -- \
    env "E2E_PLANT_FAILURE=authorized-true-ast" "E2E_LOGS_ROOT=${E2E_WORK_DIR}/plant_logs" \
    /bin/bash "${SCRIPT_DIR}/rcb_09_m5_m8_foundry_ground_m7.sh"
  e2e_assert_eq "auth_ok_authorized-true-ast" "${E2E_LAST_EXIT}" "0"
  exit 0
fi

if e2e_plant "planted-sorry-bypass"; then
  e2e_step "plant_sorry_t09" "Delegate planted-sorry check to rcb_09b_lean_capsules.sh (must fail)"
  e2e_cmd --name "delegate_planted-sorry-bypass" -- \
    env "E2E_PLANT_FAILURE=planted-sorry" "E2E_LOGS_ROOT=${E2E_WORK_DIR}/plant_logs" \
    /bin/bash "${SCRIPT_DIR}/rcb_09b_lean_capsules.sh"
  e2e_assert_eq "lean_ok_planted-sorry-bypass" "${E2E_LAST_EXIT}" "0"
  exit 0
fi

SUB_LOGS="${E2E_WORK_DIR}/sub_logs"
mkdir -p "${SUB_LOGS}"

e2e_step "stage1_compose_m5_m8_stages" "Orchestrate rcb_fired_pilot_fallbacks, rcb_09b_lean_capsules, and rcb_09_m5_m8_foundry_ground_m7"
e2e_cmd --name "compose_rcb09a" -- \
  env "E2E_LOGS_ROOT=${SUB_LOGS}" /bin/bash "${SCRIPT_DIR}/rcb_fired_pilot_fallbacks.sh"
e2e_assert_eq "rcb09a_exit" "${E2E_LAST_EXIT}" "0"

e2e_cmd --name "compose_rcb09b" -- \
  env "E2E_LOGS_ROOT=${SUB_LOGS}" /bin/bash "${SCRIPT_DIR}/rcb_09b_lean_capsules.sh"
e2e_assert_eq "rcb09b_exit" "${E2E_LAST_EXIT}" "0"

if [ "${FAST_OFFLINE}" = "1" ]; then
  e2e_cmd --name "compose_rcb09_fast" -- \
    env "E2E_LOGS_ROOT=${SUB_LOGS}" /bin/bash "${SCRIPT_DIR}/rcb_09_m5_m8_foundry_ground_m7.sh" --fast-offline
else
  e2e_cmd --name "compose_rcb09_full" -- \
    env "E2E_LOGS_ROOT=${SUB_LOGS}" /bin/bash "${SCRIPT_DIR}/rcb_09_m5_m8_foundry_ground_m7.sh"
fi
e2e_assert_eq "rcb09_exit" "${E2E_LAST_EXIT}" "0"

RUN_ALL_PATH="${PATH}"
if [ "$(uname -s)" = "Darwin" ] && [ -x /bin/bash ]; then
  RUN_ALL_PATH="/bin:${PATH}"
fi

e2e_step "stage2_verify_m5_m8_plants" "Run run-all.sh --verify-plants on rcb_09b_lean_capsules and rcb_09_m5_m8_foundry_ground_m7"
for sc in rcb_09b_lean_capsules rcb_09_m5_m8_foundry_ground_m7; do
  e2e_cmd --name "verify_plants_${sc}" -- \
    env "PATH=${RUN_ALL_PATH}" "FROB_E2E_TOOL=${FROB_E2E_TOOL}" /bin/bash "${SCRIPT_DIR}/run-all.sh" \
      --script "${sc}" --verify-plants --logs-dir "${SUB_LOGS}"
  e2e_assert_eq "plants_${sc}_exit" "${E2E_LAST_EXIT}" "0"
done
