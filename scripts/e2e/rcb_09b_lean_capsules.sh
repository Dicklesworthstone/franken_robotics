#!/usr/bin/env bash
# e2e: bead=RCB-09B milestone=M5 labels=m5,reality-check,lean,formal-proofs,zero-sorry,parallel-track,solid,wp-84 gates=GATE-LEMMA-02,GATE-LEMMA-05 seed=0 timeout_s=300 needs=cpu plants=planted-sorry,planted-axiom
#
# Self-contained STD-E2E stage script for RCB-09B (Parallel Formal Proof Track:
# Standalone lean/ proof capsules verified from an empty environment with zero sorry,
# zero admit, and audited standard axioms only, covering SO(2) Lie invariants, C-03
# inertia cone, exact Farkas infeasibility, Galois torque shield, SOS LDL^T non-negativity,
# and discrete-time CBF forward invariance).
# Never deletes any file or directory (AGENTS.md Rule 6). Bash 3.2 (macOS) and Linux compatible.

set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)"
# shellcheck source=scripts/e2e/lib.sh
source "${SCRIPT_DIR}/lib.sh"

e2e_init "rcb_09b_lean_capsules" "RCB-09B" "$@"

if [ "${E2E_DRY_RUN:-0}" = "1" ]; then
  printf '[dry-run] rcb_09b_lean_capsules.sh\n'
  exit 77
fi

# ---------------------------------------------------------------------------
# Planted negative-control lanes (`--verify-plants`)
# ---------------------------------------------------------------------------
if e2e_plant "planted-sorry"; then
  e2e_step "plant_sorry" "Plant a theorem using sorry into scratch capsules dir (must be rejected by check_zero_sorry.sh)"
  PLANT_DIR="${E2E_WORK_DIR}/plant_sorry_capsules"
  mkdir -p "${PLANT_DIR}"
  cp "${E2E_REPO_ROOT}"/lean/capsules/*.lean "${PLANT_DIR}/"
  printf '\ntheorem planted_bad : False := by sorry\n' >> "${PLANT_DIR}/galois_shield.lean"
  e2e_cmd --name "verify_capsules_planted-sorry" -- \
    /bin/bash "${E2E_REPO_ROOT}/lean/tests/check_zero_sorry.sh" "${PLANT_DIR}"
  e2e_assert_eq "capsules_ok_planted-sorry" "${E2E_LAST_EXIT}" "0"
  exit 0
fi

if e2e_plant "planted-axiom"; then
  e2e_step "plant_axiom" "Plant a custom unapproved axiom into scratch capsules dir (must be rejected by check_zero_sorry.sh)"
  PLANT_DIR="${E2E_WORK_DIR}/plant_axiom_capsules"
  mkdir -p "${PLANT_DIR}"
  cp "${E2E_REPO_ROOT}"/lean/capsules/*.lean "${PLANT_DIR}/"
  printf '\naxiom planted_magic : False\ntheorem bad_ax : False := planted_magic\n#print axioms bad_ax\n' >> "${PLANT_DIR}/inertia_cone.lean"
  e2e_cmd --name "verify_capsules_planted-axiom" -- \
    /bin/bash "${E2E_REPO_ROOT}/lean/tests/check_zero_sorry.sh" "${PLANT_DIR}"
  e2e_assert_eq "capsules_ok_planted-axiom" "${E2E_LAST_EXIT}" "0"
  exit 0
fi

e2e_step "stage1_manifest_and_files" "Verify all 4 Lean proof capsules and lean/capsules.toml manifest exist"
e2e_assert_file "lean_manifest" "${E2E_REPO_ROOT}/lean/capsules.toml"
e2e_assert_file "cap_lie" "${E2E_REPO_ROOT}/lean/capsules/lie_invariants.lean"
e2e_assert_file "cap_inertia" "${E2E_REPO_ROOT}/lean/capsules/inertia_cone.lean"
e2e_assert_file "cap_farkas" "${E2E_REPO_ROOT}/lean/capsules/farkas_exact_rat.lean"
e2e_assert_file "cap_galois" "${E2E_REPO_ROOT}/lean/capsules/galois_shield.lean"

e2e_step "stage2_empty_env_kernel_verify" "Verify all 4 capsules from an empty environment via lean kernel with zero sorry/admit and standard axioms only"
e2e_cmd --name "check_zero_sorry_capsules" -- \
  /bin/bash "${E2E_REPO_ROOT}/lean/tests/check_zero_sorry.sh" "${E2E_REPO_ROOT}/lean/capsules"
e2e_assert_eq "zero_sorry_exit" "${E2E_LAST_EXIT}" "0"
e2e_assert_json "zero_sorry_ok" "/ok" "true"
e2e_assert_json "capsule_count" "/capsules" "4"
TOTAL_THMS="$(e2e_get --file "${E2E_LAST_STDOUT}" "/total_theorems")"
e2e_assert_num "theorems_verified" "${TOTAL_THMS}" ">=" "16"

e2e_step "stage3_negative_control_planted_sorry_inline" "Verify planted sorry is rejected deterministically on the clean lane too"
NC_DIR="${E2E_WORK_DIR}/nc_sorry"
mkdir -p "${NC_DIR}"
cp "${E2E_REPO_ROOT}"/lean/capsules/*.lean "${NC_DIR}/"
printf '\ntheorem nc_bad : False := by sorry\n' >> "${NC_DIR}/farkas_exact_rat.lean"
e2e_cmd --name "nc_rejects_sorry" --expect-exit "1" -- \
  /bin/bash "${E2E_REPO_ROOT}/lean/tests/check_zero_sorry.sh" "${NC_DIR}"
e2e_assert_eq "nc_sorry_exit_1" "${E2E_LAST_EXIT}" "1"
e2e_assert_json "nc_sorry_error" "/error" "forbidden-proof-token"
