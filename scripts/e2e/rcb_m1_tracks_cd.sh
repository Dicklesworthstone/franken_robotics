#!/usr/bin/env bash
# e2e: bead=RCB-T06 milestone=M1 labels=m1,reality-check,test,e2e,negative-control,tracks-cd,conformal,raptorq,wp-84 gates=GATE-CHRON-03 seed=0 timeout_s=900 needs=cpu plants=cal-test-leak,unrepairable-10pct-loss
#
# Companion Test & E2E Suite for M1 Tracks C & D (RCB-T06, frob-wp-84-rc-bridge-se9as.24):
# Orchestrates all composed Track C/D + Lever M11/M15 stage scripts:
#   - rcb_07c_iekf_shield_chronicle.sh (RCB-07C)
#   - rcb_07d_analyze_spec_arena.sh (RCB-07D)
#   - rcb_17_mondrian_crc.sh (RCB-17)
#   - rcb_20_raptorq_por.sh (RCB-20)
# Plus verifies all 8 planted negative controls across Tracks C/D via `run-all.sh --verify-plants`.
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

e2e_init "rcb_m1_tracks_cd" "RCB-T06" "${PASSTHRU[@]+"${PASSTHRU[@]}"}"

if [ "${E2E_DRY_RUN:-0}" = "1" ]; then
  printf '[dry-run] rcb_m1_tracks_cd.sh\n'
  exit 77
fi

# ---------------------------------------------------------------------------
# Planted negative-control lanes (`--verify-plants`)
# ---------------------------------------------------------------------------
if e2e_plant "cal-test-leak"; then
  e2e_step "plant_cal_leak_t06" "Delegate cal-test-leak plant to rcb_17_mondrian_crc.sh (must fail)"
  e2e_cmd --name "delegate_cal-test-leak" -- \
    env "E2E_PLANT_FAILURE=cal-test-leak" "E2E_LOGS_ROOT=${E2E_WORK_DIR}/plant_logs" \
    /bin/bash "${SCRIPT_DIR}/rcb_17_mondrian_crc.sh"
  e2e_assert_eq "split_ok_cal-test-leak" "${E2E_LAST_EXIT}" "0"
  exit 0
fi

if e2e_plant "unrepairable-10pct-loss"; then
  e2e_step "plant_por_10pct_t06" "Delegate unrepairable-10pct-loss plant to rcb_20_raptorq_por.sh (must fail)"
  e2e_cmd --name "delegate_unrepairable-10pct-loss" -- \
    env "E2E_PLANT_FAILURE=unrepairable-10pct-loss" "E2E_LOGS_ROOT=${E2E_WORK_DIR}/plant_logs" \
    /bin/bash "${SCRIPT_DIR}/rcb_20_raptorq_por.sh"
  e2e_assert_eq "por_ok_unrepairable-10pct-loss" "${E2E_LAST_EXIT}" "0"
  exit 0
fi

SUB_LOGS="${E2E_WORK_DIR}/sub_logs"
mkdir -p "${SUB_LOGS}"

RUN_ALL_PATH="${PATH}"
if [ "$(uname -s)" = "Darwin" ] && [ -x /bin/bash ]; then
  RUN_ALL_PATH="/bin:${PATH}"
fi

e2e_step "stage1_verify_track_cd_inventory_and_plants" "Verify Track C/D + M11/M15 stage scripts exist and catch all 8 planted negative controls"
for sc in rcb_07c_iekf_shield_chronicle rcb_07d_analyze_spec_arena rcb_17_mondrian_crc rcb_20_raptorq_por; do
  e2e_assert_file "exists_${sc}" "${SCRIPT_DIR}/${sc}.sh"
  e2e_cmd --name "verify_plants_${sc}" -- \
    env "PATH=${RUN_ALL_PATH}" "FROB_E2E_TOOL=${FROB_E2E_TOOL}" /bin/bash "${SCRIPT_DIR}/run-all.sh" \
      --script "${sc}" --verify-plants --logs-dir "${SUB_LOGS}"
  e2e_assert_eq "plants_${sc}_exit" "${E2E_LAST_EXIT}" "0"
done

e2e_step "stage2_compose_track_c_contracts" "Run rcb_07c_iekf_shield_chronicle.sh (Galois shield + HindsightRing + PersistentUnionFind + Track C Rust crates when full)"
if [ "${FAST_OFFLINE}" = "1" ]; then
  e2e_cmd --name "compose_rcb07c" -- \
    env "E2E_LOGS_ROOT=${SUB_LOGS}" /bin/bash "${SCRIPT_DIR}/rcb_07c_iekf_shield_chronicle.sh" --fast-offline
else
  e2e_cmd --name "compose_rcb07c" -- \
    env "E2E_LOGS_ROOT=${SUB_LOGS}" /bin/bash "${SCRIPT_DIR}/rcb_07c_iekf_shield_chronicle.sh"
fi
e2e_assert_eq "rcb07c_exit" "${E2E_LAST_EXIT}" "0"

if [ "${FAST_OFFLINE}" = "0" ]; then
  e2e_step "stage3_compose_rust_track_d_levers" "Run full Rust/rch suites for rcb_07d, rcb_17, rcb_20"
  for sc in rcb_07d_analyze_spec_arena.sh rcb_17_mondrian_crc.sh rcb_20_raptorq_por.sh; do
    e2e_cmd --name "compose_${sc}" -- \
      env "E2E_LOGS_ROOT=${SUB_LOGS}" /bin/bash "${SCRIPT_DIR}/${sc}"
    e2e_assert_eq "${sc}_exit" "${E2E_LAST_EXIT}" "0"
  done
fi
