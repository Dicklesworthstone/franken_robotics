#!/usr/bin/env bash
# Build-free self-test for scripts/e2e/augur_gate_register.sh (N25d-41).
# Bash 3.2 (macOS) and Linux compatible. Never deletes files or directories (AGENTS.md Rule 6).

set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)"
REPO_ROOT="$(cd "${SCRIPT_DIR}/../../.." && pwd -P)"
TARGET="${REPO_ROOT}/scripts/e2e/augur_gate_register.sh"
E2E_TOOL="${FROB_E2E_TOOL:-${REPO_ROOT}/target/debug/frob-e2e}"

WORK="${BIG_SCRATCH:-${TMPDIR:-/tmp}}/frob-n25d-41-test-$$"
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
  stamp="$(cat "${LOGS_ROOT}/${sub}/augur_gate_register/LATEST")"
  printf '%s/%s/augur_gate_register/%s.ndjson' "${LOGS_ROOT}" "${sub}" "${stamp}"
}

# 1. Header checks
check "header_bead" "$(grep -c 'bead=N25d-41' "${TARGET}" | awk '{print ($1>=1)?1:0}')"
check "header_gates" "$(grep -c 'gates=GATE-GAUNT-01,GATE-GAUNT-10' "${TARGET}" | awk '{print ($1>=1)?1:0}')"
check "header_plants" "$(grep -c 'plants=pass-without-control,self-certified,duplicate-id,missing-kill-fallback,stale-status-table' "${TARGET}" | awk '{print ($1>=1)?1:0}')"
check "check_generated_uses_repo_root" "$(grep -Fc 'check-generated --root "${E2E_REPO_ROOT}" --json' "${TARGET}" | awk '{print ($1>=1)?1:0}')"

# 2. Dry run exits 77
DRY_RC=0
E2E_LOGS_ROOT="${LOGS_ROOT}/dry" E2E_SCRATCH_ROOT="${SCRATCH_ROOT}/dry" \
  /bin/bash "${TARGET}" --dry-run >"${WORK}/dry.out" 2>"${WORK}/dry.err" || DRY_RC=$?
check "dry_run_exits_77 (${DRY_RC})" "$([ "${DRY_RC}" = "77" ] && echo 1 || echo 0)"

# 3. Happy path (build-free audit + all 4 planted defect checks)
HAPPY_RC=0
FROB_N25D41_BUILD_FREE=1 E2E_LOGS_ROOT="${LOGS_ROOT}/happy" E2E_SCRATCH_ROOT="${SCRATCH_ROOT}/happy" \
  /bin/bash "${TARGET}" >"${WORK}/happy.out" 2>"${WORK}/happy.err" || HAPPY_RC=$?
HAPPY_LOG="$(latest_log "happy")"
check "happy_exit_0 (${HAPPY_RC})" "$([ "${HAPPY_RC}" = "0" ] && echo 1 || echo 0)"
check "happy_log_exists" "$([ -f "${HAPPY_LOG}" ] && echo 1 || echo 0)"
check "log_rows_checked_42" "$(grep -c '"name":"rows_checked","value":42' "${HAPPY_LOG}" | awk '{print ($1>=1)?1:0}')"
check "log_late_pointers_15" "$(grep -c '"name":"late_pointers_checked","value":15' "${HAPPY_LOG}" | awk '{print ($1>=1)?1:0}')"
check "log_defects_caught_5" "$(grep -c '"name":"defects_caught","value":5' "${HAPPY_LOG}" | awk '{print ($1>=1)?1:0}')"
check "log_gaunt01_controls_4" "$(grep -Fc '{"id":"GATE-GAUNT-01","measured_ok":true,"controls_caught":4}' "${HAPPY_LOG}" | awk '{print ($1==1)?1:0}')"
check "log_gaunt10_controls_1" "$(grep -Fc '{"id":"GATE-GAUNT-10","measured_ok":true,"controls_caught":1}' "${HAPPY_LOG}" | awk '{print ($1==1)?1:0}')"
check "log_gates_claimable_true" "$(grep -Fc '"gates_claimable":true' "${HAPPY_LOG}" | awk '{print ($1==1)?1:0}')"
check "log_gate_augur_01" "$(grep -c 'row_GATE-AUGUR-01_controls' "${HAPPY_LOG}" | awk '{print ($1>=1)?1:0}')"
check "log_gate_augur_24" "$(grep -c 'row_GATE-AUGUR-24_controls' "${HAPPY_LOG}" | awk '{print ($1>=1)?1:0}')"
check "log_kill_synth_cont" "$(grep -c 'row_KILL-SYNTH-CONT_controls' "${HAPPY_LOG}" | awk '{print ($1>=1)?1:0}')"
check "out_status_digest" "$(grep -c 'augur_status_table digest=' "${WORK}/happy.out" | awk '{print ($1>=1)?1:0}')"

# 4. Planted negative controls via --plant
LINT_LOGS=("${HAPPY_LOG}")
for plant_pair in \
  "pass-without-control:pass-without-control" \
  "self-certified:self-certified" \
  "duplicate-id:duplicate-id" \
  "missing-kill-fallback:missing-kill-fallback" \
  "stale-status-table:status-table-passed"; do
  p="${plant_pair%%:*}"
  needle="${plant_pair#*:}"
  PRC=0
  FROB_N25D41_BUILD_FREE=1 E2E_LOGS_ROOT="${LOGS_ROOT}/plant_${p}" E2E_SCRATCH_ROOT="${SCRATCH_ROOT}/plant_${p}" \
    /bin/bash "${TARGET}" --plant "${p}" >"${WORK}/${p}.out" 2>"${WORK}/${p}.err" || PRC=$?
  PLOG="$(latest_log "plant_${p}")"
  LINT_LOGS=("${LINT_LOGS[@]}" "${PLOG}")
  check "plant_${p}_exits_nonzero (${PRC})" "$([ "${PRC}" != "0" ] && echo 1 || echo 0)"
  caught=0
  if grep -F "${needle}" "${WORK}/${p}.out" >/dev/null 2>&1 \
     || grep -F "${needle}" "${WORK}/${p}.err" >/dev/null 2>&1 \
     || grep -F "${needle}" "${PLOG}" >/dev/null 2>&1; then
    caught=1
  fi
  check "plant_${p}_caught" "${caught}"
  # Verify every failed event in plant mode is scoped to the plant prefix (unrelated_fails=0)
  UNREL="$(python3 -I -B -c '
import json, sys
tag = sys.argv[1] + ":"
unrel = 0
for line in open(sys.argv[2], encoding="utf-8"):
    ev = json.loads(line)
    if ev.get("event") in ("assert", "metric") and ev.get("status") == "fail":
        name = str(ev.get("name", ""))
        if not (name.startswith(tag) or name.startswith("metric:" + tag)):
            unrel += 1
print(unrel)
' "${p}" "${PLOG}")"
  check "plant_${p}_unrelated_fails_0 (${UNREL})" "$([ "${UNREL}" = "0" ] && echo 1 || echo 0)"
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

printf 'augur_gate_register_test.sh: %d passed, %d failed\n' "${PASS}" "${FAIL}"
[ "${FAIL}" -eq 0 ]
