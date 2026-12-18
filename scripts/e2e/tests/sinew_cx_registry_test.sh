#!/usr/bin/env bash
# Build-free self-test for scripts/e2e/sinew_cx_registry.sh (N15-CX).
# Bash 3.2 (macOS) and Linux compatible. Never deletes files or mutates tracked files (Rule 6).

set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)"
REPO_ROOT="$(cd "${SCRIPT_DIR}/../../.." && pwd -P)"
E2E_SCRIPT="${REPO_ROOT}/scripts/e2e/sinew_cx_registry.sh"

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

SCRATCH_BASE="${BIG_SCRATCH:-${TMPDIR:-/tmp}}/frob-n15cx-test-$$"
LOGS_ROOT="${SCRATCH_BASE}/logs"
SCRATCH_ROOT="${SCRATCH_BASE}/scratch"
mkdir -p "${LOGS_ROOT}" "${SCRATCH_ROOT}"

latest_log() {
  local sub="$1"
  local stamp
  stamp="$(cat "${LOGS_ROOT}/${sub}/sinew_cx_registry/LATEST")"
  printf '%s/%s/sinew_cx_registry/%s.ndjson' "${LOGS_ROOT}" "${sub}" "${stamp}"
}

assert_contains "header_bead" "${E2E_SCRIPT}" "bead=N15-CX"
assert_contains "header_gates" "${E2E_SCRIPT}" "gates=GATE-GAUNT-01,GATE-SINEW-08"
assert_contains "header_plants" "${E2E_SCRIPT}" "plants=deleted-entry,empty-plant,late-tag-past-due,boundary-not-control"

DRY_RC=0
E2E_LOGS_ROOT="${LOGS_ROOT}/dry" E2E_SCRATCH_ROOT="${SCRATCH_ROOT}/dry" \
  /bin/bash "${E2E_SCRIPT}" --dry-run >"${SCRATCH_BASE}/dry.out" 2>&1 || DRY_RC=$?
assert_eq "dry_run_exits_77" "${DRY_RC}" "77"

HAPPY_RC=0
FROB_N15_CX_BUILD_FREE=1 E2E_LOGS_ROOT="${LOGS_ROOT}/happy" E2E_SCRATCH_ROOT="${SCRATCH_ROOT}/happy" \
  /bin/bash "${E2E_SCRIPT}" >"${SCRATCH_BASE}/happy.out" 2>&1 || HAPPY_RC=$?
HAPPY_LOG="$(latest_log "happy")"
assert_eq "happy_exit_0" "${HAPPY_RC}" "0"
assert_contains "log_entries_13" "${HAPPY_LOG}" '"name":"entries_total"'
assert_contains "log_controls_15" "${HAPPY_LOG}" '"name":"controls_total"'
assert_contains "log_obligation_1" "${HAPPY_LOG}" '"name":"controls_obligation"'
assert_contains "log_cx_135" "${HAPPY_LOG}" 'row_CX-135'
assert_contains "log_cx_598" "${HAPPY_LOG}" 'row_CX-598'

LINT_LOGS=("${HAPPY_LOG}")
for plant in deleted-entry empty-plant late-tag-past-due boundary-not-control; do
  PRC=0
  FROB_N15_CX_BUILD_FREE=1 E2E_LOGS_ROOT="${LOGS_ROOT}/plant_${plant}" E2E_SCRATCH_ROOT="${SCRATCH_ROOT}/plant_${plant}" \
    /bin/bash "${E2E_SCRIPT}" --plant "${plant}" >"${SCRATCH_BASE}/plant_${plant}.out" 2>&1 || PRC=$?
  PLOG="$(latest_log "plant_${plant}")"
  LINT_LOGS=("${LINT_LOGS[@]}" "${PLOG}")
  assert_eq "plant_${plant}_exits_1" "${PRC}" "1"
  assert_contains "plant_${plant}_caught_in_log" "${PLOG}" "plant_${plant}_caught"
done

E2E_TOOL="${FROB_E2E_TOOL:-${REPO_ROOT}/target/debug/frob-e2e}"
if [[ -x "${E2E_TOOL}" ]]; then
  for lf in "${LINT_LOGS[@]}"; do
    LRC=0
    "${E2E_TOOL}" lint "${lf}" >"${SCRATCH_BASE}/lint_$(basename "${lf}").out" 2>&1 || LRC=$?
    assert_eq "frob_e2e_lint_$(basename "${lf}")" "${LRC}" "0"
  done
fi

echo "sinew_cx_registry_test.sh: ${PASS} passed, ${FAIL} failed"
[[ "${FAIL}" -eq 0 ]]
