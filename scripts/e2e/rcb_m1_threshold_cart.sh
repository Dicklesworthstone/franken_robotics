#!/usr/bin/env bash
# e2e: bead=RCB-T07 milestone=M1 labels=m1,reality-check,test,e2e,negative-control,threshold-cart,farkas,sos,cbf,galaxy-brain,wp-84 gates=GATE-LEMMA-00,GATE-LEMMA-04 seed=0 timeout_s=900 needs=cpu plants=tampered-farkas-dual,negative-sos-pivot
#
# Companion Test & E2E Suite for M1 Track E & Flagship Convergence (RCB-T07, frob-wp-84-rc-bridge-se9as.25):
# Orchestrates all composed Track E + Flagship + Lever M10/M17 stage scripts:
#   - rcb_07e_mission_farkas_gauntlet.sh (RCB-07E)
#   - rcb_07_m1_flagship_loop.sh (RCB-07)
#   - rcb_14_artifact_graph_voi.sh (RCB-14)
#   - rcb_15_sos_cbf_dro.sh (RCB-15)
# Plus verifies all 8 planted negative controls across Track E / Flagship via `run-all.sh --verify-plants`.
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

e2e_init "rcb_m1_threshold_cart" "RCB-T07" "${PASSTHRU[@]+"${PASSTHRU[@]}"}"

if [ "${E2E_DRY_RUN:-0}" = "1" ]; then
  printf '[dry-run] rcb_m1_threshold_cart.sh\n'
  exit 77
fi

# ---------------------------------------------------------------------------
# Planted negative-control lanes (`--verify-plants`)
# ---------------------------------------------------------------------------
if e2e_plant "tampered-farkas-dual"; then
  e2e_step "plant_farkas_t07" "Delegate tampered-farkas-dual plant to rcb_07e_mission_farkas_gauntlet.sh (must fail)"
  e2e_cmd --name "delegate_tampered-farkas-dual" -- \
    env "E2E_PLANT_FAILURE=tampered-farkas-dual" "E2E_LOGS_ROOT=${E2E_WORK_DIR}/plant_logs" \
    /bin/bash "${SCRIPT_DIR}/rcb_07e_mission_farkas_gauntlet.sh"
  e2e_assert_eq "dual_ok_tampered-farkas-dual" "${E2E_LAST_EXIT}" "0"
  exit 0
fi

if e2e_plant "negative-sos-pivot"; then
  e2e_step "plant_sos_t07" "Delegate negative-sos-pivot plant to rcb_15_sos_cbf_dro.sh (must fail)"
  e2e_cmd --name "delegate_negative-sos-pivot" -- \
    env "E2E_PLANT_FAILURE=negative-sos-pivot" "E2E_LOGS_ROOT=${E2E_WORK_DIR}/plant_logs" \
    /bin/bash "${SCRIPT_DIR}/rcb_15_sos_cbf_dro.sh"
  e2e_assert_eq "sos_ok_negative-sos-pivot" "${E2E_LAST_EXIT}" "0"
  exit 0
fi

SUB_LOGS="${E2E_WORK_DIR}/sub_logs"
mkdir -p "${SUB_LOGS}"

RUN_ALL_PATH="${PATH}"
if [ "$(uname -s)" = "Darwin" ] && [ -x /bin/bash ]; then
  RUN_ALL_PATH="/bin:${PATH}"
fi

e2e_step "stage1_verify_track_e_flagship_plants" "Verify Track E, Flagship, Lever M10/M17 stage scripts exist and catch all 8 planted controls"
for sc in rcb_07e_mission_farkas_gauntlet rcb_07_m1_flagship_loop rcb_14_artifact_graph_voi rcb_15_sos_cbf_dro; do
  e2e_assert_file "exists_${sc}" "${SCRIPT_DIR}/${sc}.sh"
  e2e_cmd --name "verify_plants_${sc}" -- \
    env "PATH=${RUN_ALL_PATH}" "FROB_E2E_TOOL=${FROB_E2E_TOOL}" /bin/bash "${SCRIPT_DIR}/run-all.sh" \
      --script "${sc}" --verify-plants --logs-dir "${SUB_LOGS}"
  e2e_assert_eq "plants_${sc}_exit" "${E2E_LAST_EXIT}" "0"
done

e2e_step "stage2_compose_flagship_threshold_cart" "Run rcb_07_m1_flagship_loop.sh (60mm/40N vs 75mm/32N analytic trade-off + the M1 type-composition test when full)"
if [ "${FAST_OFFLINE}" = "1" ]; then
  e2e_cmd --name "compose_rcb07_flagship" -- \
    env "E2E_LOGS_ROOT=${SUB_LOGS}" /bin/bash "${SCRIPT_DIR}/rcb_07_m1_flagship_loop.sh" --fast-offline
else
  e2e_cmd --name "compose_rcb07_flagship" -- \
    env "E2E_LOGS_ROOT=${SUB_LOGS}" /bin/bash "${SCRIPT_DIR}/rcb_07_m1_flagship_loop.sh"
fi
e2e_assert_eq "rcb07_flagship_exit" "${E2E_LAST_EXIT}" "0"

if [ "${FAST_OFFLINE}" = "0" ]; then
  e2e_step "stage3_compose_rust_track_e_levers" "Run full Rust/rch suites for rcb_07e, rcb_14, rcb_15"
  for sc in rcb_07e_mission_farkas_gauntlet.sh rcb_14_artifact_graph_voi.sh rcb_15_sos_cbf_dro.sh; do
    e2e_cmd --name "compose_${sc}" -- \
      env "E2E_LOGS_ROOT=${SUB_LOGS}" /bin/bash "${SCRIPT_DIR}/${sc}"
    e2e_assert_eq "${sc}_exit" "${E2E_LAST_EXIT}" "0"
  done
fi
