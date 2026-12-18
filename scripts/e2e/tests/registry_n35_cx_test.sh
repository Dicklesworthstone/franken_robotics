#!/usr/bin/env bash
# Build-free self-test for scripts/e2e/registry_n35_cx.sh (N35-CX).
# Exercises metadata/discovery, --dry-run, helper verifier negative controls,
# full stubbed-cargo end-to-end replay, real frob-e2e lint on normal and all 4
# E2E_PLANT_FAILURE arms, plus survived-plant and driver-crash fail-closed checks.
# Never deletes files or directories (AGENTS.md Rule 6).
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)"
REPO_ROOT="$(cd "${SCRIPT_DIR}/../../.." && pwd -P)"
TARGET_SCRIPT="${REPO_ROOT}/scripts/e2e/registry_n35_cx.sh"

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

SCRATCH="${BIG_SCRATCH:-${TMPDIR:-/tmp}}/frob-n35-cx-test-$$"
mkdir -p "${SCRATCH}"

# 1. Header metadata & run-all.sh discovery
assert_eq "script_executable" "$([ -x "${TARGET_SCRIPT}" ] && echo 1 || echo 0)" "1"
assert_contains "hdr_bead" "${TARGET_SCRIPT}" "bead=N35-CX"
assert_contains "hdr_milestone" "${TARGET_SCRIPT}" "milestone=M1"
assert_contains "hdr_plants" "${TARGET_SCRIPT}" "plants=drop-plant,unknown-gate,digit-changed,extra-same-as"

LIST_OUT="${SCRATCH}/run_all_list.txt"
/bin/bash "${REPO_ROOT}/scripts/e2e/run-all.sh" --script registry_n35_cx --through M1 --list > "${LIST_OUT}"
assert_contains "discovered_by_run_all" "${LIST_OUT}" "registry_n35_cx"

# 2. --dry-run exits 77 cleanly
DRY_OUT="${SCRATCH}/dry.out"
DRY_ERR="${SCRATCH}/dry.err"
DRY_RC=0
E2E_LOGS_ROOT="${SCRATCH}/dry-logs" E2E_SCRATCH_ROOT="${SCRATCH}/dry-scratch" \
  /bin/bash "${TARGET_SCRIPT}" --dry-run > "${DRY_OUT}" 2> "${DRY_ERR}" || DRY_RC=$?
assert_eq "dry_run_exit_77" "${DRY_RC}" "77"
assert_contains "dry_run_unit_test" "${DRY_OUT}" "--test counterexamples_numerics"
assert_contains "dry_run_plants" "${DRY_OUT}" "drop-plant, unknown-gate, digit-changed, extra-same-as"

# 3. Direct helper tests (_plant_output_proves_catch)
# shellcheck source=scripts/e2e/registry_n35_cx.sh
source "${TARGET_SCRIPT}"

GOOD_LOG="${SCRATCH}/good.log"
cat > "${GOOD_LOG}" <<'EOF'
running 1 test
test e2e_n35_cx_verify_and_seed ... FAILED
N35_CX_PLANT_REJECTED plant=digit-changed reasons=CX-365 digit-changed: missing 0.9969%
EOF
BAD_LOG="${SCRATCH}/bad.log"
cat > "${BAD_LOG}" <<'EOF'
running 1 test
test e2e_n35_cx_verify_and_seed ... FAILED
unrelated compile error
EOF
assert_eq "proves_catch_good" "$(_plant_output_proves_catch 101 e2e_n35_cx_verify_and_seed 0.9969% CX-365 "${GOOD_LOG}" && echo 1 || echo 0)" "1"
assert_eq "proves_catch_wrong_exit" "$(_plant_output_proves_catch 1 e2e_n35_cx_verify_and_seed 0.9969% CX-365 "${GOOD_LOG}" && echo 1 || echo 0)" "0"
assert_eq "proves_catch_missing_tok" "$(_plant_output_proves_catch 101 e2e_n35_cx_verify_and_seed 0.9969% CX-365 "${BAD_LOG}" && echo 1 || echo 0)" "0"

# 4. Stubbed-cargo full replay + all 4 E2E_PLANT_FAILURE arms + real frob-e2e lint
STUB_BIN="${SCRATCH}/bin"
mkdir -p "${STUB_BIN}"
cat > "${STUB_BIN}/cargo" <<'STUB'
#!/usr/bin/env bash
set -euo pipefail
args="$*"
if [ "${STUB_CRASH:-0}" = "1" ]; then
  printf 'simulated driver failure\n' >&2
  exit 127
fi
if [[ "${args}" == *"e2e_n35_cx_verify_and_seed"* ]]; then
  if [ -n "${FROB_N35_CX_PLANT:-}" ]; then
    if [ "${STUB_SURVIVE:-0}" = "1" ]; then
      printf 'test e2e_n35_cx_verify_and_seed ... ok\n'
      exit 0
    fi
    case "${FROB_N35_CX_PLANT}" in
      drop-plant)
        printf 'test e2e_n35_cx_verify_and_seed ... FAILED\nN35_CX_PLANT_REJECTED plant=drop-plant CX-364 drop-plant\n' >&2
        exit 101
        ;;
      unknown-gate)
        printf 'test e2e_n35_cx_verify_and_seed ... FAILED\nN35_CX_PLANT_REJECTED plant=unknown-gate CX-364 GATE-SPARK-99\n' >&2
        exit 101
        ;;
      digit-changed)
        printf 'test e2e_n35_cx_verify_and_seed ... FAILED\nN35_CX_PLANT_REJECTED plant=digit-changed CX-365 0.9969%%\n' >&2
        exit 101
        ;;
      extra-same-as)
        printf 'test e2e_n35_cx_verify_and_seed ... FAILED\nN35_CX_PLANT_REJECTED plant=extra-same-as CX-371 extra-same-as\n' >&2
        exit 101
        ;;
    esac
  fi
  printf 'N35_CX_METRICS entries=10 controls_seeded=10 bound=0 unbound=10 stale=10\n'
  printf 'N35_CX_DIGESTS catalogue=%064d controls_pass1=%064d controls_pass2=%064d\n' 1 2 2
  printf 'test e2e_n35_cx_verify_and_seed ... ok\ntest result: ok. 1 passed; 0 failed\n'
  exit 0
fi
if [[ "${args}" == *"--test counterexamples_numerics"* ]]; then
  printf 'test result: ok. 5 passed; 0 failed; 1 ignored\n'
  exit 0
fi
printf 'unexpected cargo invocation: %s\n' "${args}" >&2
exit 2
STUB
chmod +x "${STUB_BIN}/cargo"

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

RUN_RC=0
PATH="${STUB_BIN}:${PATH}" \
  E2E_LOGS_ROOT="${SCRATCH}/run-logs" \
  E2E_SCRATCH_ROOT="${SCRATCH}/run-scratch" \
  /bin/bash "${TARGET_SCRIPT}" > "${SCRATCH}/run.out" 2> "${SCRATCH}/run.err" || RUN_RC=$?
assert_eq "normal_run_exit_0" "${RUN_RC}" "0"

NDJSON="$(find "${SCRATCH}/run-logs/registry_n35_cx" -maxdepth 1 -name '*.ndjson' | head -n 1)"
assert_eq "ndjson_created" "$([ -f "${NDJSON}" ] && echo 1 || echo 0)" "1"
assert_contains "ndjson_caught_drop_plant" "${NDJSON}" '"caught_drop-plant"'
assert_contains "ndjson_caught_unknown_gate" "${NDJSON}" '"caught_unknown-gate"'
assert_contains "ndjson_caught_digit_changed" "${NDJSON}" '"caught_digit-changed"'
assert_contains "ndjson_caught_extra_same_as" "${NDJSON}" '"caught_extra-same-as"'

if [ -n "${FROB_E2E_BIN}" ]; then
  LINT_RC=0
  "${FROB_E2E_BIN}" lint "${NDJSON}" > "${SCRATCH}/lint.out" 2>&1 || LINT_RC=$?
  if [ "${LINT_RC}" -ne 0 ]; then
    cat "${SCRATCH}/lint.out" >&2
  fi
  assert_eq "normal_run_frob_e2e_lint_clean" "${LINT_RC}" "0"
  CAUGHT_N="$(tail -n 1 "${NDJSON}" | jq -er '.gates[] | select(.id=="GATE-GAUNT-01") | .controls_caught')"
  assert_eq "normal_run_controls_caught_4" "${CAUGHT_N}" "4"
fi

for plant in drop-plant unknown-gate digit-changed extra-same-as; do
  P_RC=0
  PATH="${STUB_BIN}:${PATH}" \
    E2E_PLANT_FAILURE="${plant}" \
    E2E_LOGS_ROOT="${SCRATCH}/plant-${plant}-logs" \
    E2E_SCRATCH_ROOT="${SCRATCH}/plant-${plant}-scratch" \
    /bin/bash "${TARGET_SCRIPT}" > "${SCRATCH}/p_${plant}.out" 2> "${SCRATCH}/p_${plant}.err" || P_RC=$?
  assert_eq "verify_plant_${plant}_exit_1" "${P_RC}" "1"
  P_NDJSON="$(find "${SCRATCH}/plant-${plant}-logs" -maxdepth 3 -name '*.ndjson' | head -n 1)"
  assert_contains "verify_plant_${plant}_named_assert" "${P_NDJSON}" "${plant} at N35-CX rejected"
  if [ -n "${FROB_E2E_BIN}" ]; then
    P_LINT=0
    "${FROB_E2E_BIN}" lint "${P_NDJSON}" > "${SCRATCH}/p_${plant}_lint.out" 2>&1 || P_LINT=$?
    if [ "${P_LINT}" -ne 0 ]; then
      cat "${SCRATCH}/p_${plant}_lint.out" >&2
    fi
    assert_eq "verify_plant_${plant}_frob_e2e_lint_clean" "${P_LINT}" "0"
  fi
done

# Fail-closed checks: survived plant -> exit 2 (harness_plant_survived); crashed driver -> exit 2 (harness_driver_execution_error).
SURV_RC=0
PATH="${STUB_BIN}:${PATH}" STUB_SURVIVE=1 E2E_PLANT_FAILURE="drop-plant" \
  E2E_LOGS_ROOT="${SCRATCH}/surv-logs" E2E_SCRATCH_ROOT="${SCRATCH}/surv-scratch" \
  /bin/bash "${TARGET_SCRIPT}" > "${SCRATCH}/surv.out" 2> "${SCRATCH}/surv.err" || SURV_RC=$?
assert_eq "survived_plant_exits_2" "${SURV_RC}" "2"

CRASH_RC=0
PATH="${STUB_BIN}:${PATH}" STUB_CRASH=1 E2E_PLANT_FAILURE="drop-plant" \
  E2E_LOGS_ROOT="${SCRATCH}/crash-logs" E2E_SCRATCH_ROOT="${SCRATCH}/crash-scratch" \
  /bin/bash "${TARGET_SCRIPT}" > "${SCRATCH}/crash.out" 2> "${SCRATCH}/crash.err" || CRASH_RC=$?
assert_eq "crashed_driver_exits_2" "${CRASH_RC}" "2"

printf 'registry_n35_cx_test: %d passed, %d failed\n' "${PASS}" "${FAIL}"
[ "${FAIL}" -eq 0 ]
