#!/usr/bin/env bash
# e2e: bead=RCB-T05 milestone=M1 labels=m1,reality-check,test,e2e,negative-control,tracks-ab,wp-84 gates=GATE-CHRON-03 seed=0 timeout_s=900 needs=cpu plants=bare-f64-qty,lorentz-pyramid-swap
#
# Companion Test & E2E Suite for M1 Tracks A & B (RCB-T05, frob-wp-84-rc-bridge-se9as.23):
# Orchestrates all composed Track 0/A/B stage scripts:
#   - rcb_070_m1_contracts.sh (RCB-070)
#   - rcb_07a_skeleton_actuate.sh (RCB-07A)
#   - rcb_07b_contact_reynolds_aba.sh (RCB-07B)
# Plus verifies all 6 planted negative controls across Tracks 0/A/B via `run-all.sh --verify-plants`.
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

e2e_init "rcb_m1_tracks_ab" "RCB-T05" "${PASSTHRU[@]+"${PASSTHRU[@]}"}"

if [ "${E2E_DRY_RUN:-0}" = "1" ]; then
  printf '[dry-run] rcb_m1_tracks_ab.sh\n'
  exit 77
fi

# ---------------------------------------------------------------------------
# Planted negative-control lanes (`--verify-plants`)
# ---------------------------------------------------------------------------
if e2e_plant "bare-f64-qty"; then
  e2e_step "plant_bare_f64_t05" "Delegate bare-f64-qty plant to rcb_07a_skeleton_actuate.sh (must fail)"
  e2e_cmd --name "delegate_bare-f64-qty" -- \
    env "E2E_PLANT_FAILURE=bare-f64-qty" "E2E_LOGS_ROOT=${E2E_WORK_DIR}/plant_logs" \
    /bin/bash "${SCRIPT_DIR}/rcb_07a_skeleton_actuate.sh"
  e2e_assert_eq "l6_ok_bare-f64-qty" "${E2E_LAST_EXIT}" "0"
  exit 0
fi

if e2e_plant "lorentz-pyramid-swap"; then
  e2e_step "plant_pyramid_t05" "Delegate lorentz-pyramid-swap plant to rcb_07b_contact_reynolds_aba.sh (must fail)"
  e2e_cmd --name "delegate_lorentz-pyramid-swap" -- \
    env "E2E_PLANT_FAILURE=lorentz-pyramid-swap" "E2E_LOGS_ROOT=${E2E_WORK_DIR}/plant_logs" \
    /bin/bash "${SCRIPT_DIR}/rcb_07b_contact_reynolds_aba.sh"
  e2e_assert_eq "cone_ok_lorentz-pyramid-swap" "${E2E_LAST_EXIT}" "0"
  exit 0
fi

SUB_LOGS="${E2E_WORK_DIR}/sub_logs"
mkdir -p "${SUB_LOGS}"

RUN_ALL_PATH="${PATH}"
if [ "$(uname -s)" = "Darwin" ] && [ -x /bin/bash ]; then
  RUN_ALL_PATH="/bin:${PATH}"
fi

e2e_step "stage1_verify_track_ab_inventory_and_plants" "Verify Track 0/A/B stage scripts exist and catch all 6 planted negative controls"
for sc in rcb_070_m1_contracts rcb_07a_skeleton_actuate rcb_07b_contact_reynolds_aba; do
  e2e_assert_file "exists_${sc}" "${SCRIPT_DIR}/${sc}.sh"
  e2e_cmd --name "verify_plants_${sc}" -- \
    env "PATH=${RUN_ALL_PATH}" "FROB_E2E_TOOL=${FROB_E2E_TOOL}" /bin/bash "${SCRIPT_DIR}/run-all.sh" \
      --script "${sc}" --verify-plants --logs-dir "${SUB_LOGS}"
  e2e_assert_eq "plants_${sc}_exit" "${E2E_LAST_EXIT}" "0"
done

e2e_step "stage2_compose_track_b_physics" "Run rcb_07b_contact_reynolds_aba.sh (Lorentz isotropy + discrete Noether + Track B Rust crates when full)"
if [ "${FAST_OFFLINE}" = "1" ]; then
  e2e_cmd --name "compose_rcb07b" -- \
    env "E2E_LOGS_ROOT=${SUB_LOGS}" /bin/bash "${SCRIPT_DIR}/rcb_07b_contact_reynolds_aba.sh" --fast-offline
else
  e2e_cmd --name "compose_rcb07b" -- \
    env "E2E_LOGS_ROOT=${SUB_LOGS}" /bin/bash "${SCRIPT_DIR}/rcb_07b_contact_reynolds_aba.sh"
fi
e2e_assert_eq "rcb07b_exit" "${E2E_LAST_EXIT}" "0"

if [ "${FAST_OFFLINE}" = "0" ]; then
  e2e_step "stage3_compose_rust_track_0a" "Run full Rust/rch suites for rcb_070_m1_contracts and rcb_07a_skeleton_actuate"
  for sc in rcb_070_m1_contracts.sh rcb_07a_skeleton_actuate.sh; do
    e2e_cmd --name "compose_${sc}" -- \
      env "E2E_LOGS_ROOT=${SUB_LOGS}" /bin/bash "${SCRIPT_DIR}/${sc}"
    e2e_assert_eq "${sc}_exit" "${E2E_LAST_EXIT}" "0"
  done
fi
