#!/usr/bin/env bash
# Build-free self-test for scripts/e2e/reflex_gate_register.sh (N22c-49).
# Bash 3.2 (macOS) and Linux compatible. Never deletes files or directories (AGENTS.md Rule 6).

set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)"
REPO_ROOT="$(cd "${SCRIPT_DIR}/../../.." && pwd -P)"
TARGET="${REPO_ROOT}/scripts/e2e/reflex_gate_register.sh"
E2E_TOOL="${FROB_E2E_TOOL:-${REPO_ROOT}/target/debug/frob-e2e}"

WORK="${BIG_SCRATCH:-${TMPDIR:-/tmp}}/frob-n22c-49-test-$$"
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
  stamp="$(cat "${LOGS_ROOT}/${sub}/reflex_gate_register/LATEST")"
  printf '%s/%s/reflex_gate_register/%s.ndjson' "${LOGS_ROOT}" "${sub}" "${stamp}"
}

# 1. Header and xtask-root checks
check "header_bead" "$(grep -c 'bead=N22c-49' "${TARGET}" | awk '{print ($1>=1)?1:0}')"
check "header_gates" "$(grep -c 'gates=GATE-GAUNT-01,GATE-GAUNT-10' "${TARGET}" | awk '{print ($1>=1)?1:0}')"
check "header_plants" "$(grep -c 'plants=no-control,pass-with-targets,threshold-edit,duplicate-id,stale-status-table' "${TARGET}" | awk '{print ($1>=1)?1:0}')"
check "check_generated_uses_repo_root" "$(grep -Fc 'check-generated --root "${E2E_REPO_ROOT}" --json' "${TARGET}" | awk '{print ($1>=1)?1:0}')"

# 2. Dry run exits 77
DRY_RC=0
E2E_LOGS_ROOT="${LOGS_ROOT}/dry" E2E_SCRATCH_ROOT="${SCRATCH_ROOT}/dry" \
  /bin/bash "${TARGET}" --dry-run >"${WORK}/dry.out" 2>"${WORK}/dry.err" || DRY_RC=$?
check "dry_run_exits_77 (${DRY_RC})" "$([ "${DRY_RC}" = "77" ] && echo 1 || echo 0)"

# 3. Happy path (build-free audit + determinism + 5 planted controls)
HAPPY_RC=0
FROB_N22C49_BUILD_FREE=1 E2E_LOGS_ROOT="${LOGS_ROOT}/happy" E2E_SCRATCH_ROOT="${SCRATCH_ROOT}/happy" \
  /bin/bash "${TARGET}" >"${WORK}/happy.out" 2>"${WORK}/happy.err" || HAPPY_RC=$?
HAPPY_LOG="$(latest_log "happy")"
check "happy_exit_0 (${HAPPY_RC})" "$([ "${HAPPY_RC}" = "0" ] && echo 1 || echo 0)"
check "happy_log_exists" "$([ -f "${HAPPY_LOG}" ] && echo 1 || echo 0)"
check "log_gates_checked_23" "$(grep -c '"name":"gates_checked","value":23' "${HAPPY_LOG}" | awk '{print ($1>=1)?1:0}')"
check "log_kills_checked_12" "$(grep -c '"name":"kills_checked","value":12' "${HAPPY_LOG}" | awk '{print ($1>=1)?1:0}')"
check "log_defects_caught_5" "$(grep -c '"name":"defects_caught","value":5' "${HAPPY_LOG}" | awk '{print ($1>=1)?1:0}')"
check "log_gaunt01_controls_4" "$(grep -Fc '{"id":"GATE-GAUNT-01","measured_ok":true,"controls_caught":4}' "${HAPPY_LOG}" | awk '{print ($1==1)?1:0}')"
check "log_gaunt10_controls_1" "$(grep -Fc '{"id":"GATE-GAUNT-10","measured_ok":true,"controls_caught":1}' "${HAPPY_LOG}" | awk '{print ($1==1)?1:0}')"
check "log_gates_claimable_true" "$(grep -Fc '"gates_claimable":true' "${HAPPY_LOG}" | awk '{print ($1==1)?1:0}')"
check "log_audit_verified_output" "$(grep -Fc '"name":"reflex_audit_verified_output","kind":"eq","status":"pass"' "${HAPPY_LOG}" | awk '{print ($1==1)?1:0}')"
check "log_audit_deterministic" "$(grep -Fc '"name":"reflex_audit_deterministic","kind":"eq","status":"pass"' "${HAPPY_LOG}" | awk '{print ($1==1)?1:0}')"

# Anti-false-pass: verify audit stdout artifact is non-empty
AUDIT_STDOUT="$(find "${LOGS_ROOT}/happy" "${SCRATCH_ROOT}/happy" -name '*.stdout' -exec grep -lF 'reflex_audit ok:' {} + 2>/dev/null | head -n 1 || true)"
AUDIT_NONEMPTY=0
if [ -n "${AUDIT_STDOUT}" ] && [ -s "${AUDIT_STDOUT}" ]; then
  AUDIT_NONEMPTY=1
fi
check "audit_stdout_nonempty_and_verified" "${AUDIT_NONEMPTY}"

# 4. Planted negative controls via --plant
LINT_LOGS=("${HAPPY_LOG}")
for plant_pair in \
  "no-control:missing-controls" \
  "pass-with-targets:pass-with-targets" \
  "threshold-edit:threshold-edit-without-amendment" \
  "duplicate-id:duplicate-id" \
  "stale-status-table:stale-status-table"; do
  p="${plant_pair%%:*}"
  needle="${plant_pair#*:}"
  PRC=0
  FROB_N22C49_BUILD_FREE=1 E2E_LOGS_ROOT="${LOGS_ROOT}/plant_${p}" E2E_SCRATCH_ROOT="${SCRATCH_ROOT}/plant_${p}" \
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

printf 'reflex_gate_register_test.sh: %d passed, %d failed\n' "${PASS}" "${FAIL}"
[ "${FAIL}" -eq 0 ]
