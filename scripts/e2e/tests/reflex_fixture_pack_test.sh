#!/usr/bin/env bash
# Build-free unit and integration self-test for scripts/e2e/reflex_fixture_pack.sh (N22c-04).
# Exercises header/run-all discovery, --dry-run, scratch staging, all 3 plants
# (edited-digit, unknown-field, run-manifest-schema), behavioral replay, and real frob-e2e lint.
# Never deletes files or directories (AGENTS.md Rule 6).

set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)"
REPO_ROOT="$(cd "${SCRIPT_DIR}/../../.." && pwd -P)"
TARGET_SCRIPT="${REPO_ROOT}/scripts/e2e/reflex_fixture_pack.sh"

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

SCRATCH="${BIG_SCRATCH:-${TMPDIR:-/tmp}}/frob-n22c04-test-$$"
mkdir -p "${SCRATCH}"

# 1. Syntax, executable bit, header metadata, ADR-GAUNT-01 hygiene, and run-all discovery
assert_eq "bash_syntax" "$(/bin/bash -n "${TARGET_SCRIPT}" && echo 1 || echo 0)" "1"
assert_eq "script_executable" "$([ -x "${TARGET_SCRIPT}" ] && echo 1 || echo 0)" "1"
assert_contains "hdr_bead" "${TARGET_SCRIPT}" "bead=N22c-04"
assert_contains "hdr_milestone" "${TARGET_SCRIPT}" "milestone=M1"
assert_contains "hdr_plants" "${TARGET_SCRIPT}" "plants=edited-digit,unknown-field,run-manifest-schema"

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
/bin/bash "${REPO_ROOT}/scripts/e2e/run-all.sh" --script reflex_fixture_pack --through M1 --list > "${LIST_OUT}"
assert_contains "discovered_by_run_all" "${LIST_OUT}" "reflex_fixture_pack"

# 2. --dry-run exits 77 and logs self-test, M1 active gates, and 3 plants
DRY_OUT="${SCRATCH}/dry.out"
DRY_ERR="${SCRATCH}/dry.err"
DRY_EXIT=0
E2E_LOGS_ROOT="${SCRATCH}/dry-logs" E2E_SCRATCH_ROOT="${SCRATCH}/dry-scratch" \
  /bin/bash "${TARGET_SCRIPT}" --dry-run > "${DRY_OUT}" 2> "${DRY_ERR}" || DRY_EXIT=$?
assert_eq "dry_run_exit_77" "${DRY_EXIT}" "77"
assert_contains "dry_run_self_test" "${DRY_OUT}" "--test reflex_fixture_pack"
assert_contains "dry_run_gate_reflex_03" "${DRY_OUT}" "GATE-REFLEX-03"
assert_contains "dry_run_mutations" "${DRY_OUT}" "--features gauntlet-mutations"

DRY_NDJSON="$(find "${SCRATCH}/dry-logs" -maxdepth 3 -name '*.ndjson' | head -n 1)"
assert_eq "dry_ndjson_exists" "$([ -n "${DRY_NDJSON}" ] && [ -f "${DRY_NDJSON}" ] && echo 1 || echo 0)" "1"
assert_contains "dry_metric_primary_16" "${DRY_NDJSON}" '"fixtures_primary"'
assert_contains "dry_metric_late_8" "${DRY_NDJSON}" '"fixtures_late"'

# 3. Helper tests: staging + 3 plants mutate scratch without touching live repo
# shellcheck source=scripts/e2e/reflex_fixture_pack.sh
source "${TARGET_SCRIPT}"

for plant in edited-digit unknown-field run-manifest-schema; do
  pdir="${SCRATCH}/helper-${plant}"
  _stage_scratch_tree "${REPO_ROOT}" "${pdir}"
  before_h="$(_tree_digest "${pdir}")"
  _apply_n22c04_plant "${plant}" "${pdir}"
  after_h="$(_tree_digest "${pdir}")"
  assert_eq "plant_mutates_${plant}" "$([ "${before_h}" != "${after_h}" ] && echo 1 || echo 0)" "1"
done

# 4. Full behavioral replay + --verify-plants + real frob-e2e lint
FROB_E2E_BIN=""
for _cand in \
  "${E2E_BIN:-}" \
  "/Volumes/SANDISK_SSD/build/rch-target/frob-e2e/debug/frob-e2e" \
  "${REPO_ROOT}/target/debug/frob-e2e"; do
  if [ -n "${_cand}" ] && [ -x "${_cand}" ]; then
    FROB_E2E_BIN="${_cand}"
    break
  fi
done

STUB_BIN="${SCRATCH}/stub-bin"
mkdir -p "${STUB_BIN}"
cat > "${STUB_BIN}/cargo" <<'STUBEOF'
#!/usr/bin/env bash
set -euo pipefail
args="$*"
if [[ "${args}" == *"--list"* ]]; then
  printf 'det:g0-twice@host: test\n'
  exit 0
fi
if [[ "${args}" == *"--test reflex_fixture_pack"* ]]; then
  if [ -n "${FROB_N22C04_ROOT:-}" ]; then
    fx16="${FROB_N22C04_ROOT}/assets/fixtures/reflex/16_floating_base_allocation.toml"
    fx02="${FROB_N22C04_ROOT}/assets/fixtures/reflex/02_gauge_scoring.toml"
    if [[ "${args}" == *"pack_hand_values"* ]] && grep -Fq 'support_decimal_n = "39.25"' "${fx16}"; then
      printf 'test pack_hand_values ... FAILED\nassertion left == right: 981/25 != 39.25\n' >&2
      exit 101
    fi
    if [[ "${args}" == *"pack_loads_and_validates"* ]] && grep -Fq 'unregistered_key' "${fx02}"; then
      printf 'test pack_loads_and_validates ... FAILED\nunknown key unregistered_key\n' >&2
      exit 101
    fi
    if [[ "${args}" == *"pack_loads_and_validates"* ]] && grep -Fq 'schema = "frob.fixture/1"' "${fx02}"; then
      printf 'test pack_loads_and_validates ... FAILED\nunsupported schema frob.fixture/1\n' >&2
      exit 101
    fi
    printf 'test result: ok. 1 passed; 0 failed\n'
    exit 0
  fi
  printf 'test result: ok. 10 passed; 0 failed; 0 ignored\n'
  exit 0
fi
printf 'unexpected cargo call: %s\n' "${args}" >&2
exit 2
STUBEOF
chmod +x "${STUB_BIN}/cargo"

RUN_EXIT=0
PATH="${STUB_BIN}:${PATH}" \
  E2E_LOGS_ROOT="${SCRATCH}/run-logs" \
  E2E_SCRATCH_ROOT="${SCRATCH}/run-scratch" \
  /bin/bash "${TARGET_SCRIPT}" > "${SCRATCH}/run.out" 2> "${SCRATCH}/run.err" || RUN_EXIT=$?
assert_eq "replay_honest_exit_77" "${RUN_EXIT}" "77"

RUN_NDJSON="$(find "${SCRATCH}/run-logs" -maxdepth 3 -name '*.ndjson' | head -n 1)"
assert_eq "replay_ndjson_exists" "$([ -n "${RUN_NDJSON}" ] && [ -f "${RUN_NDJSON}" ] && echo 1 || echo 0)" "1"
if [ -n "${FROB_E2E_BIN}" ]; then
  LINT_RC=0
  "${FROB_E2E_BIN}" lint "${RUN_NDJSON}" > "${SCRATCH}/run_lint.out" 2>&1 || LINT_RC=$?
  if [ "${LINT_RC}" -ne 0 ]; then
    cat "${SCRATCH}/run_lint.out" >&2
  fi
  assert_eq "replay_frob_e2e_lint_clean" "${LINT_RC}" "0"
fi

for plant in edited-digit unknown-field run-manifest-schema; do
  P_RC=0
  PATH="${STUB_BIN}:${PATH}" \
    E2E_PLANT_FAILURE="${plant}" \
    E2E_LOGS_ROOT="${SCRATCH}/plant-${plant}-logs" \
    E2E_SCRATCH_ROOT="${SCRATCH}/plant-${plant}-scratch" \
    /bin/bash "${TARGET_SCRIPT}" > "${SCRATCH}/p_${plant}.out" 2> "${SCRATCH}/p_${plant}.err" || P_RC=$?
  assert_eq "verify_plant_${plant}_exits_1" "${P_RC}" "1"
  if [ -n "${FROB_E2E_BIN}" ]; then
    P_NDJSON="$(find "${SCRATCH}/plant-${plant}-logs" -maxdepth 3 -name '*.ndjson' | head -n 1)"
    P_LINT=0
    "${FROB_E2E_BIN}" lint "${P_NDJSON}" > "${SCRATCH}/p_${plant}_lint.out" 2>&1 || P_LINT=$?
    if [ "${P_LINT}" -ne 0 ]; then
      cat "${SCRATCH}/p_${plant}_lint.out" >&2
    fi
    assert_eq "verify_plant_${plant}_lint_clean" "${P_LINT}" "0"
  fi
done

printf 'reflex_fixture_pack_test.sh: %d passed, %d failed\n' "${PASS}" "${FAIL}"
[ "${FAIL}" -eq 0 ]
