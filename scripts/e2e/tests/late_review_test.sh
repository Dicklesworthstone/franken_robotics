#!/usr/bin/env bash
# Build-free unit and end-to-end self-test for scripts/e2e/late_review.sh (N00-32).
# Exercises syntax, STD-E2E header & run-all.sh discovery, --dry-run (exit 77),
# live plain execution (all 66 mechanisms x 2 passes, live recomputations, gate coherence,
# Rounds 19-20 review log check, ready-bead check, subsystem table, negative controls),
# and live --plant verification for all three declared plants (wrong-constant,
# flipped-sign, gate-two-milestones). Never deletes files or directories (AGENTS.md Rule 6).

set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)"
REPO_ROOT="$(cd "${SCRIPT_DIR}/../../.." && pwd -P)"
TARGET_SCRIPT="${REPO_ROOT}/scripts/e2e/late_review.sh"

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

SCRATCH="${BIG_SCRATCH:-${TMPDIR:-/tmp}}/frob-n00-32-test-$$"
mkdir -p "${SCRATCH}"

# 1. Syntax, executable bit, header metadata, zero delete commands, run-all discovery
assert_eq "bash_syntax" "$(/bin/bash -n "${TARGET_SCRIPT}" && echo 1 || echo 0)" "1"
assert_eq "script_executable" "$([ -x "${TARGET_SCRIPT}" ] && echo 1 || echo 0)" "1"
assert_contains "hdr_bead" "${TARGET_SCRIPT}" "bead=N00-32"
assert_contains "hdr_milestone" "${TARGET_SCRIPT}" "milestone=M0"
assert_contains "hdr_labels" "${TARGET_SCRIPT}" "labels=delivery,exit-review,gauntlet"
assert_contains "hdr_plants" "${TARGET_SCRIPT}" "plants=wrong-constant,flipped-sign,gate-two-milestones"

if grep -En '(^|[[:space:]])(rm|unlink|rmdir)[[:space:]]' "${TARGET_SCRIPT}" | grep -Ev '^[0-9]+:[[:space:]]*#' >/dev/null 2>&1; then
  assert_eq "no_delete_cmds" "0" "1"
else
  assert_eq "no_delete_cmds" "1" "1"
fi

LIST_OUT="${SCRATCH}/run_all_list.txt"
/bin/bash "${REPO_ROOT}/scripts/e2e/run-all.sh" --script late_review --through M0 --list > "${LIST_OUT}"
assert_contains "discovered_by_run_all" "${LIST_OUT}" "late_review"

# 2. --dry-run exits 77 cleanly
DRY_OUT="${SCRATCH}/dry_run.out"
DRY_ERR="${SCRATCH}/dry_run.err"
DRY_EXIT=0
E2E_LOGS_ROOT="${SCRATCH}/dry-logs" E2E_SCRATCH_ROOT="${SCRATCH}/dry-scratch" \
  /bin/bash "${TARGET_SCRIPT}" --dry-run > "${DRY_OUT}" 2> "${DRY_ERR}" || DRY_EXIT=$?
assert_eq "dry_run_exit_77" "${DRY_EXIT}" "77"
assert_contains "dry_run_mentions_n0032" "${DRY_OUT}" "N00-32"

# 3. Live plain run (zero cargo builds)
PLAIN_OUT="${SCRATCH}/plain.out"
PLAIN_ERR="${SCRATCH}/plain.err"
PLAIN_EXIT=0
E2E_LOGS_ROOT="${SCRATCH}/plain-logs" E2E_SCRATCH_ROOT="${SCRATCH}/plain-scratch" \
  /bin/bash "${TARGET_SCRIPT}" > "${PLAIN_OUT}" 2> "${PLAIN_ERR}" || PLAIN_EXIT=$?
assert_eq "plain_run_exit_0" "${PLAIN_EXIT}" "0"
assert_contains "plain_table_total_66" "${PLAIN_OUT}" "TOTAL"
assert_contains "plain_ok_line" "${PLAIN_OUT}" "OK: 66/66 mechanisms reviewed (Rounds 19 & 20)"
assert_contains "plain_zero_ready_crit" "${PLAIN_OUT}" "(0 on ready beads)"

PLAIN_NDJSON="$(find "${SCRATCH}/plain-logs" -maxdepth 3 -name '*.ndjson' | head -n 1)"
assert_eq "plain_ndjson_exists" "$([ -n "${PLAIN_NDJSON}" ] && [ -f "${PLAIN_NDJSON}" ] && echo 1 || echo 0)" "1"
assert_contains "plain_ndjson_mechanisms_reviewed" "${PLAIN_NDJSON}" '"mechanisms_reviewed"'
assert_contains "plain_ndjson_critical_open" "${PLAIN_NDJSON}" '"critical_findings_open"'
assert_contains "plain_ndjson_summary" "${PLAIN_NDJSON}" '"event":"summary"'

# 4. Live --plant runs via run-all.sh --verify-plants (must catch all 3 plants cleanly)
VP_OUT="${SCRATCH}/verify_plants.out"
VP_ERR="${SCRATCH}/verify_plants.err"
VP_EXIT=0
E2E_LOGS_ROOT="${SCRATCH}/vp-logs" E2E_SCRATCH_ROOT="${SCRATCH}/vp-scratch" \
  /bin/bash "${REPO_ROOT}/scripts/e2e/run-all.sh" --script late_review --through M0 --verify-plants \
  > "${VP_OUT}" 2> "${VP_ERR}" || VP_EXIT=$?
assert_eq "verify_plants_exit_0" "${VP_EXIT}" "0"

printf 'late_review_test.sh: %d passed, %d failed\n' "${PASS}" "${FAIL}"
[ "${FAIL}" -eq 0 ]
