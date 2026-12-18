#!/usr/bin/env bash
# Build-free self-test for scripts/e2e/verbs_{operator,session,weights}.sh.
# Compatible with bash 3.2 (macOS) and Linux. Never deletes files or directories (AGENTS.md Rule 6).
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)"
REPO_ROOT="$(cd "${SCRIPT_DIR}/../../.." && pwd -P)"

PASS=0
FAIL=0

pass() {
  PASS=$((PASS + 1))
  printf 'PASS: %s\n' "$1"
}

fail() {
  FAIL=$((FAIL + 1))
  printf 'FAIL: %s\n' "$1" >&2
}

for cluster in operator session weights; do
  script="${REPO_ROOT}/scripts/e2e/verbs_${cluster}.sh"
  if bash -n "${script}"; then
    pass "bash -n scripts/e2e/verbs_${cluster}.sh"
  else
    fail "bash -n scripts/e2e/verbs_${cluster}.sh"
  fi

  DRY_RC=0
  E2E_DRY_RUN=1 bash "${script}" >/dev/null 2>&1 || DRY_RC=$?
  if [ "${DRY_RC}" -eq 77 ]; then
    pass "verbs_${cluster}.sh --dry-run exited 77"
  else
    fail "verbs_${cluster}.sh --dry-run exited ${DRY_RC}, expected 77"
  fi

  if bash "${script}" --fast-offline >/dev/null 2>&1; then
    pass "verbs_${cluster}.sh --fast-offline passed"
  else
    fail "verbs_${cluster}.sh --fast-offline failed"
  fi

  for plant in alias missing-row renamed-field; do
    PRC=0
    E2E_PLANT_FAILURE="${plant}" bash "${script}" --fast-offline >/dev/null 2>&1 || PRC=$?
    if [ "${PRC}" -ne 0 ] && [ "${PRC}" -ne 77 ]; then
      pass "verbs_${cluster}.sh plant ${plant} caught (exit ${PRC})"
    else
      fail "verbs_${cluster}.sh plant ${plant} escaped (exit ${PRC})"
    fi
  done

  if [ "${cluster}" = "operator" ]; then
    PRC=0
    E2E_PLANT_FAILURE="interim-dropped" bash "${script}" --fast-offline >/dev/null 2>&1 || PRC=$?
    if [ "${PRC}" -ne 0 ] && [ "${PRC}" -ne 77 ]; then
      pass "verbs_operator.sh plant interim-dropped caught (exit ${PRC})"
    else
      fail "verbs_operator.sh plant interim-dropped escaped (exit ${PRC})"
    fi
  fi

  if [ -x "${REPO_ROOT}/target/debug/frob-e2e" ]; then
    LATEST_LOG="$(find "${REPO_ROOT}/target/e2e-logs/verbs_${cluster}" -maxdepth 1 -name '*.ndjson' 2>/dev/null | sort | tail -n 1 || true)"
    if [ -n "${LATEST_LOG}" ] && "${REPO_ROOT}/target/debug/frob-e2e" lint "${LATEST_LOG}" >/dev/null 2>&1; then
      pass "frob-e2e lint passed on verbs_${cluster} log"
    else
      fail "frob-e2e lint failed on verbs_${cluster} log"
    fi
  fi
done

printf 'SUMMARY: pass=%d fail=%d\n' "${PASS}" "${FAIL}"
[ "${FAIL}" -eq 0 ]
