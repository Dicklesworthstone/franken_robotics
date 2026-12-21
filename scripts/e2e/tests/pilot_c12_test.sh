#!/usr/bin/env bash
# Build-free self-test for scripts/e2e/pilot_c12.sh (N10a-19).
# Bash 3.2 (macOS) and Linux compatible. Never deletes files or directories (AGENTS.md Rule 6).

set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)"
REPO_ROOT="$(cd "${SCRIPT_DIR}/../../.." && pwd -P)"
TARGET="${REPO_ROOT}/scripts/e2e/pilot_c12.sh"
E2E_TOOL="${FROB_E2E_TOOL:-${REPO_ROOT}/target/debug/frob-e2e}"

WORK="${BIG_SCRATCH:-${TMPDIR:-/tmp}}/frob-n10a-19-test-$$"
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
  stamp="$(cat "${LOGS_ROOT}/${sub}/pilot_c12/LATEST")"
  printf '%s/%s/pilot_c12/%s.ndjson' "${LOGS_ROOT}" "${sub}" "${stamp}"
}

# 1. Header checks
check "header_bead" "$(grep -c 'bead=N10a-19' "${TARGET}" | awk '{print ($1>=1)?1:0}')"
check "header_gates" "$(grep -c 'gates=GATE-GAUNT-08,GATE-SKEL-06' "${TARGET}" | awk '{print ($1>=1)?1:0}')"
check "header_plants" "$(grep -c 'plants=omit-bus-influence,hash-only-reuse,no-memo-aa,additive-peak-bus' "${TARGET}" | awk '{print ($1>=1)?1:0}')"

# 2. Dry run exits 77
DRY_RC=0
E2E_LOGS_ROOT="${LOGS_ROOT}/dry" E2E_SCRATCH_ROOT="${SCRATCH_ROOT}/dry" \
  /bin/bash "${TARGET}" --dry-run >"${WORK}/dry.out" 2>"${WORK}/dry.err" || DRY_RC=$?
check "dry_run_exits_77 (${DRY_RC})" "$([ "${DRY_RC}" = "77" ] && echo 1 || echo 0)"

# 3. Happy path (full 64-edit pilot + 4 potency controls + 7 unit tests + receipt digest match)
HAPPY_RC=0
E2E_LOGS_ROOT="${LOGS_ROOT}/happy" E2E_SCRATCH_ROOT="${SCRATCH_ROOT}/happy" \
  /bin/bash "${TARGET}" >"${WORK}/happy.out" 2>"${WORK}/happy.err" || HAPPY_RC=$?
HAPPY_LOG="$(latest_log "happy")"
check "happy_exit_0 (${HAPPY_RC})" "$([ "${HAPPY_RC}" = "0" ] && echo 1 || echo 0)"
check "happy_log_exists" "$([ -f "${HAPPY_LOG}" ] && echo 1 || echo 0)"
check "log_edits_64" "$(grep -c '"name":"edits_completed","value":64' "${HAPPY_LOG}" | awk '{print ($1>=1)?1:0}')"
check "log_stale_0" "$(grep -c '"name":"stale_count","value":0' "${HAPPY_LOG}" | awk '{print ($1>=1)?1:0}')"
check "out_summary_verdict" "$(grep -c 'summary pilot=PILOT-C-12 verdict=falsifier-rejected' "${WORK}/happy.out" | awk '{print ($1>=1)?1:0}')"

# 4. All four potency plants via --plant exit non-zero and are caught
LINT_LOGS=("${HAPPY_LOG}")
for plant in omit-bus-influence hash-only-reuse no-memo-aa additive-peak-bus; do
  PRC=0
  E2E_LOGS_ROOT="${LOGS_ROOT}/plant_${plant}" E2E_SCRATCH_ROOT="${SCRATCH_ROOT}/plant_${plant}" \
    /bin/bash "${TARGET}" --plant "${plant}" >"${WORK}/${plant}.out" 2>"${WORK}/${plant}.err" || PRC=$?
  PLOG="$(latest_log "plant_${plant}")"
  LINT_LOGS=("${LINT_LOGS[@]}" "${PLOG}")
  check "plant_${plant}_exits_nonzero (${PRC})" "$([ "${PRC}" != "0" ] && echo 1 || echo 0)"
  caught=0
  if grep -F "${plant}:" "${PLOG}" >/dev/null 2>&1; then
    caught=1
  fi
  check "plant_${plant}_caught_in_log" "${caught}"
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

printf 'pilot_c12_test.sh: %d passed, %d failed\n' "${PASS}" "${FAIL}"
[ "${FAIL}" -eq 0 ]
