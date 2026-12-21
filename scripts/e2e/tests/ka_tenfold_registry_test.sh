#!/usr/bin/env bash
# Build-free self-test for scripts/e2e/ka_tenfold_registry.sh (N39-KA).
# Bash 3.2 (macOS) and Linux compatible. Never deletes files or mutates tracked files (Rule 6).

set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)"
REPO_ROOT="$(cd "${SCRIPT_DIR}/../../.." && pwd -P)"
E2E_SCRIPT="${REPO_ROOT}/scripts/e2e/ka_tenfold_registry.sh"

PASS=0
FAIL=0

assert_eq() {
  local label="$1" got="$2" exp="$3"
  if [[ "${got}" == "${exp}" ]]; then
    echo "  PASS: ${label} (${got})"
    PASS=$((PASS + 1))
  else
    echo "  FAIL: ${label} (got='${got}', expected='${exp}')" >&2
    FAIL=$((FAIL + 1))
  fi
}

assert_contains() {
  local label="$1" file="$2" needle="$3"
  if grep -q -- "${needle}" "${file}"; then
    echo "  PASS: ${label}"
    PASS=$((PASS + 1))
  else
    echo "  FAIL: ${label} (missing '${needle}' in ${file})" >&2
    FAIL=$((FAIL + 1))
  fi
}

SCRATCH_BASE="${BIG_SCRATCH:-${TMPDIR:-/tmp}}/frob-n39ka-test-$$"
LOGS_ROOT="${SCRATCH_BASE}/logs"
SCRATCH_ROOT="${SCRATCH_BASE}/scratch"
mkdir -p "${LOGS_ROOT}" "${SCRATCH_ROOT}"

latest_log() {
  local sub="$1"
  local stamp
  stamp="$(cat "${LOGS_ROOT}/${sub}/ka_tenfold_registry/LATEST")"
  printf '%s/%s/ka_tenfold_registry/%s.ndjson' "${LOGS_ROOT}" "${sub}" "${stamp}"
}

assert_contains "header_bead" "${E2E_SCRIPT}" "bead=N39-KA"
assert_contains "header_milestone" "${E2E_SCRIPT}" "milestone=M3"
assert_contains "header_plants" "${E2E_SCRIPT}" "plants=tampered-fixture-b,widened-tolerance,mismatched-same-as"

DRY_RC=0
E2E_LOGS_ROOT="${LOGS_ROOT}/dry" E2E_SCRATCH_ROOT="${SCRATCH_ROOT}/dry" \
  /bin/bash "${E2E_SCRIPT}" --dry-run >"${SCRATCH_BASE}/dry.out" 2>&1 || DRY_RC=$?
assert_eq "dry_run_exits_77" "${DRY_RC}" "77"
assert_contains "dry_run_tenfold" "${SCRATCH_BASE}/dry.out" "test ka_tenfold_registry"
assert_contains "dry_run_printout" "${SCRATCH_BASE}/dry.out" "test known_answers_printout"

HAPPY_RC=0
FROB_N39_KA_BUILD_FREE=1 E2E_LOGS_ROOT="${LOGS_ROOT}/happy" E2E_SCRATCH_ROOT="${SCRATCH_ROOT}/happy" \
  /bin/bash "${E2E_SCRIPT}" >"${SCRATCH_BASE}/happy.out" 2>&1 || HAPPY_RC=$?
HAPPY_LOG="$(latest_log "happy")"
if [ "${HAPPY_RC}" != 0 ]; then cat "${SCRATCH_BASE}/happy.out" >&2; fi
assert_eq "happy_exit_0" "${HAPPY_RC}" "0"

python3 -B - "${HAPPY_LOG}" <<'PY'
import json, pathlib, sys
log = [json.loads(line) for line in pathlib.Path(sys.argv[1]).read_text(encoding="utf-8").splitlines()]
metrics = {e["name"]: e["value"] for e in log if e["event"] == "metric"}
assert metrics["rows_loaded"] == 30
assert metrics["rows_reproduced"] == 30
assert metrics["controls_separated"] == 30
assert metrics["fact_rows_awaiting_rerun"] == 3
assert metrics["unmapped_labels"] == 0
assert metrics["plants_caught"] == 3
for n in range(992, 1022):
    assert any(k.startswith(f"row_KA-{n}_") for k in metrics), f"missing metric for KA-{n}"
# No tautological row_KA-* equality assertions.
taut = [e for e in log if e["event"] == "assert" and e.get("name", "").startswith("row_KA-")]
assert not taut, f"unexpected tautological row asserts: {taut}"
assert log[-1]["gates"] == [] and not log[-1]["gates_claimable"]
PY
assert_eq "all_metrics_and_summary" "$?" "0"

LINT_LOGS=("${HAPPY_LOG}")
for plant in tampered-fixture-b widened-tolerance mismatched-same-as; do
  PRC=0
  FROB_N39_KA_BUILD_FREE=1 E2E_LOGS_ROOT="${LOGS_ROOT}/plant_${plant}" E2E_SCRATCH_ROOT="${SCRATCH_ROOT}/plant_${plant}" \
    /bin/bash "${E2E_SCRIPT}" --plant "${plant}" >"${SCRATCH_BASE}/plant_${plant}.out" 2>&1 || PRC=$?
  PLOG="$(latest_log "plant_${plant}")"
  LINT_LOGS=("${LINT_LOGS[@]}" "${PLOG}")
  assert_eq "plant_${plant}_exits_1" "${PRC}" "1"
  assert_contains "plant_${plant}_caught_in_log" "${PLOG}" \
    "\"name\":\"plant_${plant}_caught\",\"kind\":\"eq\",\"status\":\"fail\",\"observed\":\"1\",\"expected\":\"0\""
done

E2E_TOOL="${FROB_E2E_TOOL:-${REPO_ROOT}/target/debug/frob-e2e}"
if [[ -x "${E2E_TOOL}" ]]; then
  for lf in "${LINT_LOGS[@]}"; do
    LRC=0
    "${E2E_TOOL}" lint "${lf}" >"${SCRATCH_BASE}/lint_$(basename "${lf}").out" 2>&1 || LRC=$?
    assert_eq "frob_e2e_lint_$(basename "${lf}")" "${LRC}" "0"
  done
fi

echo "ka_tenfold_registry_test.sh: ${PASS} passed, ${FAIL} failed"
[[ "${FAIL}" -eq 0 ]]
