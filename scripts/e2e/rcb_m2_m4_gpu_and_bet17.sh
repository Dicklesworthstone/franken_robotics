#!/usr/bin/env bash
# e2e: bead=RCB-T08 milestone=M3 labels=m2,m3,m4,reality-check,test,e2e,negative-control,gpu,bet-17,overflow,orbit,fdr,wp-84 gates=GATE-SPARK-05,GATE-TENFOLD-06,KILL-D1,KILL-METAL,KILL-RANK seed=0 timeout_s=900 needs=cpu plants=overflow-code-conflated,asymmetric-slope-no-bypass
#
# Companion Test & E2E Suite for M2-M4 (RCB-T08, frob-wp-84-rc-bridge-se9as.26):
# Orchestrates all composed M2-M4 + Lever M12/M16/M18 stage scripts:
#   - rcb_08a_m2_kill_gates.sh (RCB-08A)
#   - rcb_08_m3_m4_worlds_tenfold.sh (RCB-08)
#   - rcb_18_ldfi_roughpath_fdr.sh (RCB-18)
#   - rcb_19_orbit_schrodinger.sh (RCB-19)
# Plus verifies all 8 planted negative controls across M2-M4 via `run-all.sh --verify-plants`.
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

e2e_init "rcb_m2_m4_gpu_and_bet17" "RCB-T08" "${PASSTHRU[@]+"${PASSTHRU[@]}"}"

if [ "${E2E_DRY_RUN:-0}" = "1" ]; then
  printf '[dry-run] rcb_m2_m4_gpu_and_bet17.sh\n'
  exit 77
fi

# ---------------------------------------------------------------------------
# Planted negative-control lanes (`--verify-plants`)
# ---------------------------------------------------------------------------
if e2e_plant "overflow-code-conflated"; then
  e2e_step "plant_c6_t08" "Delegate overflow-code-conflated plant to rcb_08a_m2_kill_gates.sh (must fail)"
  e2e_cmd --name "delegate_overflow-code-conflated" -- \
    env "E2E_PLANT_FAILURE=overflow-code-conflated" "E2E_LOGS_ROOT=${E2E_WORK_DIR}/plant_logs" \
    /bin/bash "${SCRIPT_DIR}/rcb_08a_m2_kill_gates.sh"
  e2e_assert_eq "c6_ok_overflow-code-conflated" "${E2E_LAST_EXIT}" "0"
  exit 0
fi

if e2e_plant "asymmetric-slope-no-bypass"; then
  e2e_step "plant_orbit_t08" "Delegate asymmetric-slope-no-bypass plant to rcb_19_orbit_schrodinger.sh (must fail)"
  e2e_cmd --name "delegate_asymmetric-slope-no-bypass" -- \
    env "E2E_PLANT_FAILURE=asymmetric-slope-no-bypass" "E2E_LOGS_ROOT=${E2E_WORK_DIR}/plant_logs" \
    /bin/bash "${SCRIPT_DIR}/rcb_19_orbit_schrodinger.sh"
  e2e_assert_eq "orbit_ok_asymmetric-slope-no-bypass" "${E2E_LAST_EXIT}" "0"
  exit 0
fi

SUB_LOGS="${E2E_WORK_DIR}/sub_logs"
mkdir -p "${SUB_LOGS}"

RUN_ALL_PATH="${PATH}"
if [ "$(uname -s)" = "Darwin" ] && [ -x /bin/bash ]; then
  RUN_ALL_PATH="/bin:${PATH}"
fi

e2e_step "stage1_verify_m2_m4_plants" "Verify M2-M4 + Lever M16/M18 stage scripts exist and catch all 8 planted negative controls"
for sc in rcb_08a_m2_kill_gates rcb_08_m3_m4_worlds_tenfold rcb_18_ldfi_roughpath_fdr rcb_19_orbit_schrodinger; do
  e2e_assert_file "exists_${sc}" "${SCRIPT_DIR}/${sc}.sh"
  e2e_cmd --name "verify_plants_${sc}" -- \
    env "PATH=${RUN_ALL_PATH}" "FROB_E2E_TOOL=${FROB_E2E_TOOL}" /bin/bash "${SCRIPT_DIR}/run-all.sh" \
      --script "${sc}" --verify-plants --logs-dir "${SUB_LOGS}"
  e2e_assert_eq "plants_${sc}_exit" "${E2E_LAST_EXIT}" "0"
done

e2e_step "stage2_compose_m2_m4_fast_stages" "Run rcb_08a_m2_kill_gates and rcb_08_m3_m4_worlds_tenfold"
e2e_cmd --name "compose_rcb08a" -- \
  env "E2E_LOGS_ROOT=${SUB_LOGS}" /bin/bash "${SCRIPT_DIR}/rcb_08a_m2_kill_gates.sh"
e2e_assert_eq "rcb08a_exit" "${E2E_LAST_EXIT}" "0"

if [ "${FAST_OFFLINE}" = "1" ]; then
  e2e_cmd --name "compose_rcb08" -- \
    env "E2E_LOGS_ROOT=${SUB_LOGS}" /bin/bash "${SCRIPT_DIR}/rcb_08_m3_m4_worlds_tenfold.sh" --fast-offline
else
  e2e_cmd --name "compose_rcb08" -- \
    env "E2E_LOGS_ROOT=${SUB_LOGS}" /bin/bash "${SCRIPT_DIR}/rcb_08_m3_m4_worlds_tenfold.sh"
fi
e2e_assert_eq "rcb08_exit" "${E2E_LAST_EXIT}" "0"

if [ "${FAST_OFFLINE}" = "0" ]; then
  e2e_step "stage3_compose_rust_m2_m4_levers" "Run full Rust/rch suites for rcb_18 and rcb_19"
  for sc in rcb_18_ldfi_roughpath_fdr.sh rcb_19_orbit_schrodinger.sh; do
    e2e_cmd --name "compose_${sc}" -- \
      env "E2E_LOGS_ROOT=${SUB_LOGS}" /bin/bash "${SCRIPT_DIR}/${sc}"
    e2e_assert_eq "${sc}_exit" "${E2E_LAST_EXIT}" "0"
  done
fi
