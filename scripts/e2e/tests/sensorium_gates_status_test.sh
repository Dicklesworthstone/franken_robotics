#!/usr/bin/env bash
# Build-free test suite for scripts/e2e/sensorium_gates_status.sh (N20b-21).
# Bash 3.2 (macOS) and Linux compatible. Never deletes files or directories (AGENTS.md Rule 6).

set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)"
REPO_ROOT="$(cd "${SCRIPT_DIR}/../../.." && pwd -P)"
TARGET="${REPO_ROOT}/scripts/e2e/sensorium_gates_status.sh"
E2E_TOOL="${FROB_E2E_TOOL:-${REPO_ROOT}/target/debug/frob-e2e}"

WORK="${BIG_SCRATCH:-${TMPDIR:-/tmp}}/frob-n20b-21-test-$$"
LOGS_ROOT="${WORK}/logs"
SCRATCH_ROOT="${WORK}/scratch"
mkdir -p "${LOGS_ROOT}" "${SCRATCH_ROOT}"

PASS=0
FAIL=0

check() {
  local name="$1"
  local cond="$2"
  if [ "${cond}" = "1" ]; then
    printf '  PASS: %s\n' "${name}"
    PASS=$((PASS + 1))
  else
    printf '  FAIL: %s\n' "${name}" >&2
    FAIL=$((FAIL + 1))
  fi
}

latest_log() {
  local sub="$1"
  local stamp
  stamp="$(cat "${LOGS_ROOT}/${sub}/sensorium_gates_status/LATEST")"
  printf '%s/%s/sensorium_gates_status/%s.ndjson' "${LOGS_ROOT}" "${sub}" "${stamp}"
}

# 1. Header checks
check "header_bead" "$(grep -c 'bead=N20b-21' "${TARGET}" | awk '{print ($1>=1)?1:0}')"
check "header_gates" "$(grep -c 'gates=GATE-GAUNT-01' "${TARGET}" | awk '{print ($1>=1)?1:0}')"
check "header_plants" "$(grep -c 'plants=duplicate-gate-sens-01,removed-control-gate-sens-01,copied-threshold-pass' "${TARGET}" | awk '{print ($1>=1)?1:0}')"

# 2. Dry run exits 77
DRY_RC=0
E2E_LOGS_ROOT="${LOGS_ROOT}/dry" E2E_SCRATCH_ROOT="${SCRATCH_ROOT}/dry" \
  /bin/bash "${TARGET}" --dry-run >"${WORK}/dry.out" 2>"${WORK}/dry.err" || DRY_RC=$?
check "dry_run_exits_77 (${DRY_RC})" "$([ "${DRY_RC}" = "77" ] && echo 1 || echo 0)"

# 3. Happy path (build-free audit)
HAPPY_RC=0
FROB_N20B_21_BUILD_FREE=1 E2E_LOGS_ROOT="${LOGS_ROOT}/happy" E2E_SCRATCH_ROOT="${SCRATCH_ROOT}/happy" \
  /bin/bash "${TARGET}" >"${WORK}/happy.out" 2>"${WORK}/happy.err" || HAPPY_RC=$?
HAPPY_LOG="$(latest_log "happy")"
check "happy_exit_0 (${HAPPY_RC})" "$([ "${HAPPY_RC}" = "0" ] && echo 1 || echo 0)"
check "happy_log_exists" "$([ -f "${HAPPY_LOG}" ] && echo 1 || echo 0)"
check "log_gate_sens_01" "$(grep -c 'gate_GATE-SENS-01_controls' "${HAPPY_LOG}" | awk '{print ($1>=1)?1:0}')"
check "log_gate_sens_18" "$(grep -c 'gate_GATE-SENS-18_controls' "${HAPPY_LOG}" | awk '{print ($1>=1)?1:0}')"
check "log_m1_due_5" "$(grep -c '"name":"sensorium_M1_due_not_run_parts","value":5' "${HAPPY_LOG}" | awk '{print ($1>=1)?1:0}')"
check "log_m4_due_23" "$(grep -c '"name":"sensorium_M4_due_not_run_parts","value":23' "${HAPPY_LOG}" | awk '{print ($1>=1)?1:0}')"

# 4. Planted negative controls via --plant
LINT_LOGS=("${HAPPY_LOG}")
for plant_pair in \
  "duplicate-gate-sens-01:duplicate-id" \
  "removed-control-gate-sens-01:no-control" \
  "copied-threshold-pass:pass-copied-threshold"; do
  p="${plant_pair%%:*}"
  needle="${plant_pair#*:}"
  PRC=0
  FROB_N20B_21_BUILD_FREE=1 E2E_LOGS_ROOT="${LOGS_ROOT}/plant_${p}" E2E_SCRATCH_ROOT="${SCRATCH_ROOT}/plant_${p}" \
    /bin/bash "${TARGET}" --plant "${p}" >"${WORK}/${p}.out" 2>"${WORK}/${p}.err" || PRC=$?
  PLOG="$(latest_log "plant_${p}")"
  LINT_LOGS=("${LINT_LOGS[@]}" "${PLOG}")
  check "plant_${p}_exits_1 (${PRC})" "$([ "${PRC}" != "0" ] && echo 1 || echo 0)"
  caught=0
  if grep -F "${needle}" "${WORK}/${p}.out" >/dev/null 2>&1 \
     || grep -F "${needle}" "${WORK}/${p}.err" >/dev/null 2>&1 \
     || grep -F "${needle}" "${PLOG}" >/dev/null 2>&1; then
    caught=1
  fi
  check "plant_${p}_caught" "${caught}"
done

# 5. Lint every emitted NDJSON log with frob-e2e lint
if [ -x "${E2E_TOOL}" ]; then
  for f in "${LINT_LOGS[@]}"; do
    base="$(basename "${f}")"
    LRC=0
    "${E2E_TOOL}" lint "${f}" >"${WORK}/${base}.lint.out" 2>"${WORK}/${base}.lint.err" || LRC=$?
    check "frob_e2e_lint_${base} (${LRC})" "$([ "${LRC}" = "0" ] && echo 1 || echo 0)"
  done
fi

printf 'sensorium_gates_status_test.sh: %d passed, %d failed\n' "${PASS}" "${FAIL}"
[ "${FAIL}" -eq 0 ]
