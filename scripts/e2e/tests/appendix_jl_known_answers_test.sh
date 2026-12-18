#!/usr/bin/env bash
# Build-free self-test for scripts/e2e/appendix_jl_known_answers.sh (NJLx-02, GATE-GAUNT-02).
# Exercises real live registries, isolated scratch plants, --dry-run, and real frob-e2e lint.
# Never modifies committed files or deletes files/dirs (Rule 6).
# Bash 3.2 (macOS) and Linux compatible.

set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)"
REPO_ROOT="$(cd "${SCRIPT_DIR}/../../.." && pwd -P)"
E2E_SCRIPT="${REPO_ROOT}/scripts/e2e/appendix_jl_known_answers.sh"

PASS=0
FAIL=0

assert_eq() {
  local label="$1" got="$2" exp="$3"
  if [[ "${got}" == "${exp}" ]]; then
    echo "  PASS: ${label} (${got})"
    PASS=$((PASS + 1))
  else
    echo "  FAIL: ${label} (got='${got}', expected='${exp}')" >&2
    FAIL=$((FAIL + 1))
  fi
}

assert_contains() {
  local label="$1" file="$2" needle="$3"
  if grep -q -- "${needle}" "${file}"; then
    echo "  PASS: ${label}"
    PASS=$((PASS + 1))
  else
    echo "  FAIL: ${label} (missing '${needle}' in ${file})" >&2
    FAIL=$((FAIL + 1))
  fi
}

SCRATCH_BASE="${BIG_SCRATCH:-${TMPDIR:-/tmp}}/frob-njlx02-test-$$"
LOGS_ROOT="${SCRATCH_BASE}/logs"
SCRATCH_ROOT="${SCRATCH_BASE}/scratch"
mkdir -p "${LOGS_ROOT}" "${SCRATCH_ROOT}"

latest_log() {
  local sub="$1"
  local stamp
  stamp="$(cat "${LOGS_ROOT}/${sub}/appendix_jl_known_answers/LATEST")"
  printf '%s/%s/appendix_jl_known_answers/%s.ndjson' "${LOGS_ROOT}" "${sub}" "${stamp}"
}

# 1. Header and shell checks.
assert_contains "header_bead" "${E2E_SCRIPT}" "bead=NJLx-02"
assert_contains "header_milestone" "${E2E_SCRIPT}" "milestone=M1"
assert_contains "header_gates" "${E2E_SCRIPT}" "gates=GATE-GAUNT-02"
assert_contains "header_plants" "${E2E_SCRIPT}" "plants=stale-tag,empty-control,foreign-number"
assert_contains "uses_e2e_tier" "${E2E_SCRIPT}" "e2e_tier --name \"g0_laws_appendix_jl\" --tier g0_laws"

# 2. --dry-run exits 77 cleanly.
DRY_RC=0
E2E_LOGS_ROOT="${LOGS_ROOT}/dry" E2E_SCRATCH_ROOT="${SCRATCH_ROOT}/dry" \
  /bin/bash "${E2E_SCRIPT}" --dry-run >"${SCRATCH_BASE}/dry.out" 2>&1 || DRY_RC=$?
assert_eq "dry_run_exits_77" "${DRY_RC}" "77"

# 3. Live build-free audit happy path on real registries.
HAPPY_RC=0
FROB_APPENDIX_JL_BUILD_FREE=1 E2E_LOGS_ROOT="${LOGS_ROOT}/happy" E2E_SCRATCH_ROOT="${SCRATCH_ROOT}/happy" \
  /bin/bash "${E2E_SCRIPT}" >"${SCRATCH_BASE}/happy.out" 2>&1 || HAPPY_RC=$?
HAPPY_LOG="$(latest_log "happy")"
assert_eq "happy_exit_0" "${HAPPY_RC}" "0"
assert_contains "log_rows_loaded_18" "${HAPPY_LOG}" '"name":"rows_loaded"'
assert_contains "log_gate_gaunt_02" "${HAPPY_LOG}" 'GATE-GAUNT-02'
assert_contains "log_ka_922" "${HAPPY_LOG}" 'row_KA-922_appendix-j-baseline-243'
assert_contains "log_ka_939" "${HAPPY_LOG}" 'row_KA-939_appendix-l9-second-sealed-request'
assert_contains "log_registry_unchanged" "${HAPPY_LOG}" 'registry_unchanged'

# 4. All three planted defects fail loudly naming each plant.
LINT_LOGS=("${HAPPY_LOG}")
for plant in stale-tag empty-control foreign-number; do
  PRC=0
  FROB_APPENDIX_JL_BUILD_FREE=1 E2E_LOGS_ROOT="${LOGS_ROOT}/plant_${plant}" E2E_SCRATCH_ROOT="${SCRATCH_ROOT}/plant_${plant}" \
    /bin/bash "${E2E_SCRIPT}" --plant "${plant}" >"${SCRATCH_BASE}/plant_${plant}.out" 2>&1 || PRC=$?
  PLOG="$(latest_log "plant_${plant}")"
  LINT_LOGS=("${LINT_LOGS[@]}" "${PLOG}")
  assert_eq "plant_${plant}_exits_1" "${PRC}" "1"
  assert_contains "plant_${plant}_caught_in_log" "${PLOG}" "plant_${plant}_caught"
done

# 5. Real frob-e2e lint check on all generated NDJSON logs (0 findings required).
E2E_TOOL="${FROB_E2E_TOOL:-${REPO_ROOT}/target/debug/frob-e2e}"
if [[ -x "${E2E_TOOL}" ]]; then
  for lf in "${LINT_LOGS[@]}"; do
    LRC=0
    "${E2E_TOOL}" lint "${lf}" >"${SCRATCH_BASE}/lint_$(basename "${lf}").out" 2>&1 || LRC=$?
    assert_eq "frob_e2e_lint_$(basename "${lf}")" "${LRC}" "0"
  done
fi

echo "appendix_jl_known_answers_test.sh: ${PASS} passed, ${FAIL} failed"
[[ "${FAIL}" -eq 0 ]]
