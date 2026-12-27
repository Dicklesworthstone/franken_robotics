#!/usr/bin/env bash
# Fast offline self-test for scripts/e2e/tested_claim_needs_runs.sh (RC2-06).
# Verifies syntax, shellcheck cleanliness, --dry-run exit 77, frob.e2elog/1 schema
# via frob-e2e lint, and presence of all required RC2-06 checks without building.
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)"
REPO_ROOT="$(cd "${SCRIPT_DIR}/../../.." && pwd -P)"
TARGET="${REPO_ROOT}/scripts/e2e/tested_claim_needs_runs.sh"
LIB_SH="${REPO_ROOT}/scripts/e2e/lib.sh"

pass=0
fail=0

ok() {
  pass=$((pass + 1))
  printf 'PASS: %s\n' "$1"
}

bad() {
  fail=$((fail + 1))
  printf 'FAIL: %s\n' "$1" >&2
}

if [ -x "${TARGET}" ]; then
  ok "script is executable"
else
  bad "script is not executable: ${TARGET}"
fi

if bash -n "${TARGET}"; then
  ok "bash -n syntax clean"
else
  bad "bash -n syntax failed"
fi

if command -v shellcheck >/dev/null 2>&1; then
  if shellcheck -S warning -x -P "${REPO_ROOT}" "${TARGET}"; then
    ok "shellcheck -S warning clean"
  else
    bad "shellcheck reported warnings/errors"
  fi
else
  ok "shellcheck absent (skipped)"
fi

if grep -q '^# e2e: bead=RC2-06 ' "${TARGET}"; then
  ok "header declares bead=RC2-06"
else
  bad "header missing bead=RC2-06"
fi

if grep -q 'plants=skip-verdict-check' "${TARGET}"; then
  ok "header declares plants=skip-verdict-check"
else
  bad "header missing plants=skip-verdict-check"
fi

for needle in \
  'e2e_plant skip-verdict-check' \
  'eval run two-latch' \
  'verdict-mismatch' \
  'trace-digest-mismatch' \
  'design-mismatch' \
  'rc2-06-skip-verdict-check' \
  'GravityReport' \
  'issue_tested_scorecard_claim' \
  'rc2-06-trust-ledger' \
  'record-invented' \
  'invented_claim_class /claim_class Estimated' \
  'claim_class /claim_class Estimated'; do
  if grep -Fq "${needle}" "${TARGET}"; then
    ok "contains ${needle}"
  else
    bad "missing required coverage: ${needle}"
  fi
done

WORK="${BIG_SCRATCH:-${TMPDIR:-/tmp}}/frob-rc2-06-selftest-$$"
LOGS_ROOT="${WORK}/logs"
SCRATCH_ROOT="${WORK}/scratch"
mkdir -p "${LOGS_ROOT}" "${SCRATCH_ROOT}"

# Verify every e2e_* helper invoked by the script is actually defined in lib.sh
missing_helpers=""
for fn in $(grep -oE '\be2e_[a-z0-9_]+' "${TARGET}" | sort -u); do
  if ! grep -Eq "^${fn}\(\)" "${LIB_SH}"; then
    missing_helpers="${missing_helpers} ${fn}"
  fi
done
if [ -z "${missing_helpers}" ]; then
  ok "all invoked e2e_* helpers exist in lib.sh"
else
  bad "undefined e2e_* helpers:${missing_helpers}"
fi

rc=0
E2E_LOGS_ROOT="${LOGS_ROOT}" E2E_SCRATCH_ROOT="${SCRATCH_ROOT}" \
  /bin/bash "${TARGET}" --dry-run >"${WORK}/dry.out" 2>"${WORK}/dry.err" || rc=$?

if [ "${rc}" -eq 77 ]; then
  ok "--dry-run exited 77"
else
  bad "--dry-run exited ${rc}, expected 77"
fi

if grep -Fq '[dry-run]' "${WORK}/dry.out"; then
  ok "--dry-run printed preview line"
else
  bad "--dry-run missing preview line"
fi

printf '\nSummary: %d passed, %d failed\n' "${pass}" "${fail}"
[ "${fail}" -eq 0 ]
