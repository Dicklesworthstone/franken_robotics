#!/usr/bin/env bash
# Build-free unit and end-to-end self-test for scripts/e2e/review_rounds.sh (N00-30).
# Exercises syntax, executable bit, STD-E2E header & run-all.sh discovery, --dry-run (exit 77),
# live plain execution (4 external rounds, 107 recomputed SHA-256 digests, 219 findings,
# 51 open criticals honestly blocking review_complete, per-round table, negative controls),
# and live --verify-plants across all 3 declared plants (wrong-constant, undefined-symbol,
# contradicted-dependency). Never deletes files or directories (AGENTS.md Rule 6).

set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)"
REPO_ROOT="$(cd "${SCRIPT_DIR}/../../.." && pwd -P)"
TARGET_SCRIPT="${REPO_ROOT}/scripts/e2e/review_rounds.sh"

PASS=0
FAIL=0

assert_eq() {
  local name="$1" got="$2" want="$3"
  if [ "${got}" = "${want}" ]; then
    PASS=$((PASS + 1))
  else
    printf 'FAIL [%s]: got=%s want=%s\n' "${name}" "${got}" "${want}" >&2
    FAIL=$((FAIL + 1))
  fi
}

assert_contains() {
  local name="$1" file="$2" needle="$3"
  if grep -Fq -- "${needle}" "${file}"; then
    PASS=$((PASS + 1))
  else
    printf 'FAIL [%s]: missing %s in %s\n' "${name}" "${needle}" "${file}" >&2
    FAIL=$((FAIL + 1))
  fi
}

SCRATCH="${BIG_SCRATCH:-${TMPDIR:-/tmp}}/frob-n00-30-test-$$"
mkdir -p "${SCRATCH}"

# 1. Syntax, executable bit, header metadata, zero delete commands, run-all discovery
assert_eq "bash_syntax" "$(/bin/bash -n "${TARGET_SCRIPT}" && echo 1 || echo 0)" "1"
assert_eq "script_executable" "$([ -x "${TARGET_SCRIPT}" ] && echo 1 || echo 0)" "1"
assert_contains "hdr_bead" "${TARGET_SCRIPT}" "bead=N00-30"
assert_contains "hdr_milestone" "${TARGET_SCRIPT}" "milestone=M0"
assert_contains "hdr_labels" "${TARGET_SCRIPT}" "labels=delivery,exit-review,gauntlet"
assert_contains "hdr_plants" "${TARGET_SCRIPT}" "plants=wrong-constant,undefined-symbol,contradicted-dependency"

if grep -En '(^|[[:space:]])(rm|unlink|rmdir)[[:space:]]' "${TARGET_SCRIPT}" | grep -Ev '^[0-9]+:[[:space:]]*#' >/dev/null 2>&1; then
  assert_eq "no_delete_cmds" "0" "1"
else
  assert_eq "no_delete_cmds" "1" "1"
fi

LIST_OUT="${SCRATCH}/run_all_list.txt"
/bin/bash "${REPO_ROOT}/scripts/e2e/run-all.sh" --script review_rounds --through M0 --list > "${LIST_OUT}"
assert_contains "discovered_by_run_all" "${LIST_OUT}" "review_rounds"

# 2. --dry-run exits 77 cleanly
DRY_OUT="${SCRATCH}/dry_run.out"
DRY_ERR="${SCRATCH}/dry_run.err"
DRY_EXIT=0
E2E_LOGS_ROOT="${SCRATCH}/dry-logs" E2E_SCRATCH_ROOT="${SCRATCH}/dry-scratch" \
  /bin/bash "${TARGET_SCRIPT}" --dry-run > "${DRY_OUT}" 2> "${DRY_ERR}" || DRY_EXIT=$?
assert_eq "dry_run_exit_77" "${DRY_EXIT}" "77"
assert_contains "dry_run_mentions_n0030" "${DRY_OUT}" "N00-30"

# 3. Live plain run (zero cargo builds)
PLAIN_OUT="${SCRATCH}/plain.out"
PLAIN_ERR="${SCRATCH}/plain.err"
PLAIN_EXIT=0
E2E_LOGS_ROOT="${SCRATCH}/plain-logs" E2E_SCRATCH_ROOT="${SCRATCH}/plain-scratch" \
  /bin/bash "${TARGET_SCRIPT}" > "${PLAIN_OUT}" 2> "${PLAIN_ERR}" || PLAIN_EXIT=$?
assert_eq "plain_run_exit_0" "${PLAIN_EXIT}" "0"
assert_contains "plain_table_header" "${PLAIN_OUT}" "Round | Log# | Materials"
assert_contains "plain_summary_line" "${PLAIN_OUT}" "digests_verified=107/107"
assert_contains "plain_honest_incomplete" "${PLAIN_OUT}" "review_complete=False"

PLAIN_NDJSON="$(find "${SCRATCH}/plain-logs" -maxdepth 2 -name '*.ndjson' | head -n 1)"
assert_eq "plain_ndjson_exists" "$([ -n "${PLAIN_NDJSON}" ] && [ -f "${PLAIN_NDJSON}" ] && echo 1 || echo 0)" "1"
assert_contains "plain_ndjson_rounds_recorded" "${PLAIN_NDJSON}" '"rounds_recorded"'
assert_contains "plain_ndjson_critical_open" "${PLAIN_NDJSON}" '"critical_findings_open"'
assert_contains "plain_ndjson_summary" "${PLAIN_NDJSON}" '"event":"summary"'

# 4. Live --plant runs via run-all.sh --verify-plants (must catch all 3 plants cleanly)
VP_OUT="${SCRATCH}/verify_plants.out"
VP_ERR="${SCRATCH}/verify_plants.err"
VP_EXIT=0
E2E_LOGS_ROOT="${SCRATCH}/vp-logs" E2E_SCRATCH_ROOT="${SCRATCH}/vp-scratch" \
  /bin/bash "${REPO_ROOT}/scripts/e2e/run-all.sh" --script review_rounds --through M0 --verify-plants \
  > "${VP_OUT}" 2> "${VP_ERR}" || VP_EXIT=$?
assert_eq "verify_plants_exit_0" "${VP_EXIT}" "0"

printf 'review_rounds_test.sh: %d passed, %d failed\n' "${PASS}" "${FAIL}"
[ "${FAIL}" -eq 0 ]
