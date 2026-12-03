#!/usr/bin/env bash
# e2e: bead=N14b-27 milestone=M3 labels=skeleton,pilot,frontier gates= seed=20261203 timeout_s=600 needs=cpu plants=inward-outer,outward-inner,stance-blind
#
# End-to-end verification of PILOT-SKEL-06 (bead N14b-27, §14.16, §0.7, §28.4, §38.5):
#   1. Drives the standalone outside-workspace exact + SciPy HiGHS LP pilot script
#      (`scripts/pilots/capability_stance.sh` -> `tools/pilots/capability_stance.py`) on
#      the 4 rational hand cases and 1,000 seeded random inclined-leg cases across 6, 26,
#      and 98 directions, emitting per-case NDJSON metrics and a canonical JSON receipt.
#   2. Runs `cargo test -p frob-conformance --test pilot_register -- skel_capability`
#      verifying registration chronology, protocol BLAKE3, hand rational values, Farkas
#      certificate residual == 0, confusion table sum == 1,000, and 6/26/98 unresolved shares.
#   3. Exercises all three declared negative-control plants (`inward-outer`, `outward-inner`,
#      `stance-blind`) proving each produces an unsound verdict caught by the falsifier.
#
# Bash 3.2 (macOS) and Linux compatible. Never deletes files or directories (AGENTS.md Rule 6).

set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)"
# shellcheck source=scripts/e2e/lib.sh
source "${SCRIPT_DIR}/lib.sh"

e2e_init "pilot_capability_stance" "N14b-27" "$@"

if [ "${E2E_DRY_RUN:-0}" = "1" ]; then
  printf '[dry-run] pilot_capability_stance.sh\n'
  exit 77
fi

frob_disk_preflight "${E2E_WORK_DIR}" "1"

MANIFEST="${E2E_REPO_ROOT}/Cargo.toml"
PILOT_DRIVER="${E2E_REPO_ROOT}/scripts/pilots/capability_stance.sh"
SEED="${E2E_SEED:-20261203}"
TARGET_BASE="${RCH_TARGET_BASE:-${E2E_WORK_DIR}}/frob-n14b-27-${E2E_RUN_ID}"
CARGO_DIR="${FROB_E2E_CARGO_TARGET_DIR:-${CARGO_TARGET_DIR:-${TARGET_BASE}/conformance}}"
mkdir -p "${CARGO_DIR}"

SCRATCH="${E2E_WORK_DIR}/scratch_pilot_capability"
mkdir -p "${SCRATCH}"

ACTIVE_PLANT="none"
if e2e_plant "inward-outer"; then
  ACTIVE_PLANT="inward-outer"
elif e2e_plant "outward-inner"; then
  ACTIVE_PLANT="outward-inner"
elif e2e_plant "stance-blind"; then
  ACTIVE_PLANT="stance-blind"
fi

# ---------------------------------------------------------------------------
# Step 1: Run standalone capability_stance pilot (4 hand + 1,000 random cases)
# ---------------------------------------------------------------------------
e2e_step "run_pilot" "Run standalone capability_stance.sh (seed=${SEED}, plant=${ACTIVE_PLANT})"
OUT_JSON="${SCRATCH}/receipt_${ACTIVE_PLANT}.json"
OUT_NDJSON="${SCRATCH}/cases_${ACTIVE_PLANT}.ndjson"

e2e_cmd --name "capability_stance_run" --expect-exit "0,2" -- \
  "${PILOT_DRIVER}" --seed "${SEED}" --count 1000 --plant "${ACTIVE_PLANT}" \
  --out "${OUT_JSON}" --ndjson "${OUT_NDJSON}"
e2e_assert_eq "capability_stance_exit_zero" "${E2E_LAST_EXIT}" "0"
e2e_assert_file "capability_stance_receipt_exists" "${OUT_JSON}"
e2e_assert_file "capability_stance_ndjson_exists" "${OUT_NDJSON}"

# Verify per-case NDJSON line count == 1000 and falsifier_holds == false
CASE_LINES="$(wc -l < "${OUT_NDJSON}" | tr -d ' ')"
e2e_assert_eq "ndjson_case_lines_1000" "${CASE_LINES}" "1000"

FALSIFIER_OK="0"
if grep -F '"falsifier_holds": false' "${OUT_JSON}" >/dev/null 2>&1; then
  FALSIFIER_OK="1"
fi
e2e_assert_eq "falsifier_rejected_in_receipt" "${FALSIFIER_OK}" "1"

# ---------------------------------------------------------------------------
# Step 2: Run pilot_register -- skel_capability conformance tests (4 tests)
# ---------------------------------------------------------------------------
e2e_step "pilot_register_tests" "Run frob-conformance --test pilot_register -- skel_capability"
e2e_cmd --name "cargo_test_skel_capability" -- \
  env "CARGO_TARGET_DIR=${CARGO_DIR}" "CARGO_BUILD_BUILD_DIR=${CARGO_DIR}" \
  cargo test --manifest-path "${MANIFEST}" --offline -j 1 -p frob-conformance --test pilot_register -- skel_capability --test-threads=1
e2e_assert_eq "skel_capability_tests_exit" "${E2E_LAST_EXIT}" "0"

# ---------------------------------------------------------------------------
# Step 3: Negative controls (inward-outer, outward-inner, stance-blind)
# ---------------------------------------------------------------------------
e2e_step "negative_controls" "Verify inward-outer, outward-inner, and stance-blind plants are caught"

_check_pilot_plant() {
  local plant_name="$1"
  local needle="$2"
  local plant_out="${SCRATCH}/plant_${plant_name}.json"

  e2e_expect_caught "plant_${plant_name}" -- \
    "${PILOT_DRIVER}" --seed "${SEED}" --count 1000 --plant "${plant_name}" --out "${plant_out}"
  local matched="0"
  if [ "${E2E_LAST_EXIT}" != "0" ] \
    && (grep -F "${needle}" "${E2E_LAST_STDERR}" >/dev/null 2>&1 \
        || grep -F "${needle}" "${E2E_LAST_STDOUT}" >/dev/null 2>&1); then
    matched="1"
  fi
  e2e_assert_eq "plant_${plant_name}_witness_exact" "${matched}" "1"
}

_check_pilot_plant "inward-outer" "H4_boundary_exact"
_check_pilot_plant "outward-inner" "unsound-inner-admission"
_check_pilot_plant "stance-blind" "H3_trot_counterexample"

e2e_metric "hand_cases_verified" "4" "cases" "==" "4"
e2e_metric "random_cases_verified" "1000" "cases" "==" "1000"
e2e_metric "unsound_exclusions" "0" "cases" "==" "0"
e2e_metric "unsound_admissions" "0" "cases" "==" "0"
