#!/usr/bin/env bash
# e2e: bead=UWSP-03 milestone=M0 labels=m0,wsp,frob-weights,ackermann,frontier seed=0 timeout_s=300 needs=cpu
#
# Verifies Algebraic Weight-Space Programming (frob-weights): SafeTensors canon/tamper (503),
# BD-036 stride fixture, bf16 ULP guard (504), Tikhonov projector (505), Dual Symmetry (509),
# Dormancy guard (507), Cosmetic-twin filter (508), KILL-WSP-BRICK (510), compose/bisect (506),
# AnalyticalWeightCompile physics modules, and Ackermann end-to-end head surgery.
# Never deletes any file or directory (AGENTS.md Rule 6).
# Bash 3.2 (macOS) and Linux compatible.

set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
# shellcheck source=scripts/e2e/lib.sh
source "${SCRIPT_DIR}/lib.sh"

e2e_init "wsp_ackermann_surgery" "UWSP-03" "$@"

TARGET_DIR="${RCH_TARGET_BASE:-${TMPDIR:-/tmp}}/frob-wsp-${E2E_RUN_ID}"
mkdir -p "${TARGET_DIR}"

e2e_step "stage1_adrs_and_fixtures" "Verify ADR-WSP-01..05 and FROB-REF-503..510 fixtures"
for idx in 503 504 505 506 507 508 509 \
           509_undeclared_channel 509_chiral_channel \
           509_signed_representation_on_relu_layer 509_underdetermined \
           509_defect_over_tolerance 509_precedence 510; do
  ok=0
  if [ -f "${E2E_REPO_ROOT}/fixtures/refusals/wsp/ref_${idx}.json" ] && \
     [ -f "${E2E_REPO_ROOT}/fixtures/refusals/wsp/ref_${idx}.sidecar.toml" ]; then
    ok=1
  fi
  e2e_assert_eq "fixture_wsp_${idx}" "${ok}" "1"
done

e2e_step "stage2_frob_weights_tests" "Run frob-core NWSP-REF and frob-weights tests"
if [ "${E2E_DRY_RUN:-0}" = "1" ]; then
  e2e_skip "Dry run mode skips remote cargo test execution"
  exit 0
fi

e2e_cmd --name "frob_core_nwsp_ref" -- \
  env "CARGO_TARGET_DIR=${TARGET_DIR}" \
  cargo test --offline -j 3 -p frob-core --test refusal_registry_wsp
e2e_assert_eq "frob_core_nwsp_ref_exit" "${E2E_LAST_EXIT}" "0"

e2e_cmd --name "frob_weights_all_tests" -- \
  env "CARGO_TARGET_DIR=${TARGET_DIR}" \
  cargo test --offline -j 3 -p frob-weights
e2e_assert_eq "frob_weights_all_tests_exit" "${E2E_LAST_EXIT}" "0"
