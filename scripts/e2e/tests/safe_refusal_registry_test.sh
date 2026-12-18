#!/usr/bin/env bash
# Build-free self-test for scripts/e2e/safe_refusal_registry.sh (N37-REF).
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

if bash -n "${REPO_ROOT}/scripts/e2e/safe_refusal_registry.sh"; then
  pass "bash -n scripts/e2e/safe_refusal_registry.sh"
else
  fail "bash -n scripts/e2e/safe_refusal_registry.sh"
fi

DRY_RC=0
E2E_DRY_RUN=1 bash "${REPO_ROOT}/scripts/e2e/safe_refusal_registry.sh" >/dev/null 2>&1 || DRY_RC=$?
if [ "${DRY_RC}" -eq 77 ]; then
  pass "safe_refusal_registry.sh --dry-run exited 77"
else
  fail "safe_refusal_registry.sh --dry-run exited ${DRY_RC}, expected 77"
fi

if bash "${REPO_ROOT}/scripts/e2e/safe_refusal_registry.sh" --fast-offline >/dev/null 2>&1; then
  pass "safe_refusal_registry.sh --fast-offline passed"
else
  fail "safe_refusal_registry.sh --fast-offline failed"
fi

for plant in wrong-exit-734 reintroduce-730; do
  PRC=0
  E2E_PLANT_FAILURE="${plant}" bash "${REPO_ROOT}/scripts/e2e/safe_refusal_registry.sh" --fast-offline >/dev/null 2>&1 || PRC=$?
  if [ "${PRC}" -ne 0 ] && [ "${PRC}" -ne 77 ]; then
    pass "plant ${plant} caught (exit ${PRC})"
  else
    fail "plant ${plant} escaped (exit ${PRC})"
  fi
done

if [ -x "${REPO_ROOT}/target/debug/frob-e2e" ]; then
  LATEST_LOG="$(find "${REPO_ROOT}/target/e2e-logs/safe_refusal_registry" -maxdepth 1 -name '*.ndjson' 2>/dev/null | sort | tail -n 1 || true)"
  if [ -n "${LATEST_LOG}" ] && "${REPO_ROOT}/target/debug/frob-e2e" lint "${LATEST_LOG}" >/dev/null 2>&1; then
    pass "frob-e2e lint passed on safe_refusal_registry log"
  else
    fail "frob-e2e lint failed on safe_refusal_registry log"
  fi
fi

printf 'SUMMARY: pass=%d fail=%d\n' "${PASS}" "${FAIL}"
[ "${FAIL}" -eq 0 ]
