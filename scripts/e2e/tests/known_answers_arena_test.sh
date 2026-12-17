#!/usr/bin/env bash
# Build-free unit and integration self-test for scripts/e2e/known_answers_arena.sh (N24-KA).
# Exercises header/run-all discovery, --dry-run (all 38 Arena rows + 3 plants), scratch staging
# with nested derivation directories, all 3 plants, and fail-closed catch verification.
# Never deletes files or directories (AGENTS.md Rule 6).

set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)"
REPO_ROOT="$(cd "${SCRIPT_DIR}/../../.." && pwd -P)"
TARGET_SCRIPT="${REPO_ROOT}/scripts/e2e/known_answers_arena.sh"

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

SCRATCH="${BIG_SCRATCH:-${TMPDIR:-/tmp}}/frob-n24-ka-test-$$"
mkdir -p "${SCRATCH}"

# 1. Syntax, executable bit, header metadata, and run-all.sh discovery
assert_eq "bash_syntax" "$(/bin/bash -n "${TARGET_SCRIPT}" && echo 1 || echo 0)" "1"
assert_eq "script_executable" "$([ -x "${TARGET_SCRIPT}" ] && echo 1 || echo 0)" "1"
assert_contains "hdr_bead" "${TARGET_SCRIPT}" "bead=N24-KA"
assert_contains "hdr_milestone" "${TARGET_SCRIPT}" "milestone=M1"
assert_contains "hdr_labels" "${TARGET_SCRIPT}" "labels=arena,registry"
assert_contains "hdr_seed" "${TARGET_SCRIPT}" "seed=2401"
assert_contains "hdr_plants" "${TARGET_SCRIPT}" "plants=edited-truth,dropped-row,unregistered-control"

# No frob CLI or record_gate invocations or delete commands
if grep -En '(^|[[:space:]])frob[[:space:]]|record_gate' "${TARGET_SCRIPT}" | grep -Ev '^[0-9]+:[[:space:]]*#' >/dev/null 2>&1; then
  assert_eq "no_frob_or_record_gate" "0" "1"
else
  assert_eq "no_frob_or_record_gate" "1" "1"
fi
if grep -En '(^|[[:space:]])(rm|unlink|rmdir)[[:space:]]' "${TARGET_SCRIPT}" | grep -Ev '^[0-9]+:[[:space:]]*#' >/dev/null 2>&1; then
  assert_eq "no_delete_cmds" "0" "1"
else
  assert_eq "no_delete_cmds" "1" "1"
fi

LIST_OUT="${SCRATCH}/run_all_list.txt"
/bin/bash "${REPO_ROOT}/scripts/e2e/run-all.sh" --script known_answers_arena --through M1 --list > "${LIST_OUT}"
assert_contains "discovered_by_run_all" "${LIST_OUT}" "known_answers_arena"

# 2. --dry-run exits 77 and exercises all 38 Arena rows + 5 tiers + 3 plants + NDJSON metrics
DRY_OUT="${SCRATCH}/dry_run.out"
DRY_ERR="${SCRATCH}/dry_run.err"
DRY_EXIT=0
E2E_LOGS_ROOT="${SCRATCH}/dry-logs" E2E_SCRATCH_ROOT="${SCRATCH}/dry-scratch" \
  /bin/bash "${TARGET_SCRIPT}" --dry-run > "${DRY_OUT}" 2> "${DRY_ERR}" || DRY_EXIT=$?
assert_eq "dry_run_exit_77" "${DRY_EXIT}" "77"
assert_contains "dry_run_registry_check" "${DRY_OUT}" "--test registry_check"
assert_contains "dry_run_arena_test" "${DRY_OUT}" "--test known_answers_arena"
assert_contains "dry_run_ka594" "${DRY_OUT}" "ka:KA-594"
assert_contains "dry_run_ka612" "${DRY_OUT}" "ka:KA-612"
assert_contains "dry_run_ka623" "${DRY_OUT}" "ka:KA-623"
assert_contains "dry_run_late_w1" "${DRY_OUT}" "ka:KA-ARENA-W1"
assert_contains "dry_run_late_e2" "${DRY_OUT}" "ka:KA-ARENA-E2"
assert_contains "dry_run_mutations" "${DRY_OUT}" "--features gauntlet-mutations"

NDJSON="$(find "${SCRATCH}/dry-logs" -maxdepth 3 -name '*.ndjson' | head -n 1)"
assert_eq "dry_run_ndjson_exists" "$([ -n "${NDJSON}" ] && [ -f "${NDJSON}" ] && echo 1 || echo 0)" "1"
assert_contains "ndjson_total_38" "${NDJSON}" '"arena_rows_total"'
assert_contains "ndjson_numbered_30" "${NDJSON}" '"arena_rows_numbered"'
assert_contains "ndjson_late_8" "${NDJSON}" '"arena_rows_late"'
assert_contains "ndjson_obl_11" "${NDJSON}" '"arena_rows_control_obligations"'

# 3. Direct helper tests: nested derivation staging, 3 plants, fail-closed catch verifier
# shellcheck source=scripts/e2e/known_answers_arena.sh
source "${TARGET_SCRIPT}"

for plant in edited-truth dropped-row unregistered-control; do
  pdir="${SCRATCH}/helper-${plant}"
  _stage_scratch_tree "${REPO_ROOT}" "${pdir}"
  assert_eq "nested_f1_${plant}" "$([ -f "${pdir}/docs/derivations/fixture-cart-sill-dock/ka-602.md" ] && echo 1 || echo 0)" "1"
  assert_eq "nested_f2_${plant}" "$([ -f "${pdir}/docs/derivations/fixture-quad-split-grip/ka-616.md" ] && echo 1 || echo 0)" "1"
  before_h="$(_file_digest "${pdir}/crates/frob-conformance/registry/known_answers.toml")"
  _apply_n24_plant "${plant}" "${pdir}"
  after_h="$(_file_digest "${pdir}/crates/frob-conformance/registry/known_answers.toml")"
  assert_eq "plant_mutates_${plant}" "$([ "${before_h}" != "${after_h}" ] && echo 1 || echo 0)" "1"
done

GOOD_LOG="${SCRATCH}/good_catch.log"
cat > "${GOOD_LOG}" <<'EOF'
running 1 test
test derived_values_recompute ... FAILED
panicked at assertion failed: KA-602 625/256 mismatch
EOF

BAD_TOK_LOG="${SCRATCH}/bad_tok.log"
cat > "${BAD_TOK_LOG}" <<'EOF'
running 1 test
test derived_values_recompute ... FAILED
panicked at unrelated network error
EOF

WRONG_FN_LOG="${SCRATCH}/wrong_fn.log"
cat > "${WRONG_FN_LOG}" <<'EOF'
running 1 test
test some_other_test ... FAILED
KA-602 625/256
EOF

assert_eq "proves_catch_good" "$(_plant_output_proves_catch 101 "${GOOD_LOG}" derived_values_recompute KA-602 625/256 && echo 1 || echo 0)" "1"
assert_eq "proves_catch_wrong_exit" "$(_plant_output_proves_catch 1 "${GOOD_LOG}" derived_values_recompute KA-602 625/256 && echo 1 || echo 0)" "0"
assert_eq "proves_catch_missing_tok" "$(_plant_output_proves_catch 101 "${BAD_TOK_LOG}" derived_values_recompute KA-602 625/256 && echo 1 || echo 0)" "0"
assert_eq "proves_catch_wrong_fn" "$(_plant_output_proves_catch 101 "${WRONG_FN_LOG}" derived_values_recompute KA-602 625/256 && echo 1 || echo 0)" "0"

printf 'known_answers_arena_test.sh: %d passed, %d failed\n' "${PASS}" "${FAIL}"
[ "${FAIL}" -eq 0 ]
