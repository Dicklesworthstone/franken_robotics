#!/usr/bin/env bash
# Build-free self-test for scripts/e2e/atelier_ka_registry.sh (N28-KA).
# Bash 3.2 (macOS) and Linux compatible. Never deletes files or mutates tracked files (Rule 6).

set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)"
REPO_ROOT="$(cd "${SCRIPT_DIR}/../../.." && pwd -P)"
E2E_SCRIPT="${REPO_ROOT}/scripts/e2e/atelier_ka_registry.sh"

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

SCRATCH_BASE="${BIG_SCRATCH:-${TMPDIR:-/tmp}}/frob-n28ka-test-$$"
LOGS_ROOT="${SCRATCH_BASE}/logs"
SCRATCH_ROOT="${SCRATCH_BASE}/scratch"
mkdir -p "${LOGS_ROOT}" "${SCRATCH_ROOT}"

latest_log() {
  local sub="$1"
  local stamp
  stamp="$(cat "${LOGS_ROOT}/${sub}/atelier_ka_registry/LATEST")"
  printf '%s/%s/atelier_ka_registry/%s.ndjson' "${LOGS_ROOT}" "${sub}" "${stamp}"
}

assert_contains "header_bead" "${E2E_SCRIPT}" "bead=N28-KA"
assert_contains "header_gates" "${E2E_SCRIPT}" "gates=GATE-GAUNT-02,GATE-ATEL-02,GATE-ATEL-05"
assert_contains "header_plants" "${E2E_SCRIPT}" "plants=edited-truth,private-file,broken-equivalence,changed-bundle,missing-receipt"

DRY_RC=0
E2E_LOGS_ROOT="${LOGS_ROOT}/dry" E2E_SCRATCH_ROOT="${SCRATCH_ROOT}/dry" \
  /bin/bash "${E2E_SCRIPT}" --dry-run >"${SCRATCH_BASE}/dry.out" 2>&1 || DRY_RC=$?
assert_eq "dry_run_exits_77" "${DRY_RC}" "77"

HAPPY_RC=0
FROB_N28_KA_BUILD_FREE=1 E2E_LOGS_ROOT="${LOGS_ROOT}/happy" E2E_SCRATCH_ROOT="${SCRATCH_ROOT}/happy" \
  /bin/bash "${E2E_SCRIPT}" >"${SCRATCH_BASE}/happy.out" 2>&1 || HAPPY_RC=$?
HAPPY_LOG="$(latest_log "happy")"
assert_eq "happy_exit_0" "${HAPPY_RC}" "0"
assert_contains "log_entries_27" "${HAPPY_LOG}" '"name":"entries_total"'
assert_contains "log_design_20" "${HAPPY_LOG}" '"name":"stated_control_design_rows"'
assert_contains "log_fact_4" "${HAPPY_LOG}" '"name":"fact_rows"'
assert_contains "log_no_ctrl_3" "${HAPPY_LOG}" '"name":"no_stated_control_rows"'
assert_contains "log_ka_680" "${HAPPY_LOG}" 'row_KA-680_'
assert_contains "build_free_not_claimable" "${HAPPY_LOG}" '"gates_claimable":false'
python3 -I -B - "${REPO_ROOT}" "${HAPPY_LOG}" <<'PY'
import json, pathlib, sys, tomllib

root, log = map(pathlib.Path, sys.argv[1:])
registry = root / "crates/frob-conformance/registry"
pilots = {p["id"]: p for p in tomllib.loads((registry / "pilots.toml").read_text())["pilot"]}
answers = {r["id"]: r for r in tomllib.loads((registry / "known_answers.toml").read_text())["ka"]}
events = [json.loads(line) for line in log.read_text().splitlines()]
metrics = {m["name"]: m["value"] for m in events if m["event"] == "metric"}
owed = 0
for key, ids in [("KA-682", ("01", "02")), ("KA-686", ("17",)),
                 ("KA-699", ("11",)), ("KA-701", ("07",))]:
    row = answers[key]
    reasons = [] if row["control"]["nc"] else ["control"]
    if any(pilots["PILOT-PT-" + n]["status"] != "reproduced" for n in ids):
        reasons.append("rerun")
        owed += 1
    state = "obligation:" + "+".join(reasons) if reasons else "eligible"
    prefix = f"row_{key}_{row['tier']}_{row['due']}_"
    assert [name for name in metrics if name.startswith(prefix)] == [prefix + state], key
assert int(metrics["fact_rows"]) == 4
assert int(metrics["fact_rerun_rows"]) == owed
assert int(metrics["plants_caught"]) == 5
print(f"Verified all four FACT rows, including {owed} outstanding rerun(s)")
PY
assert_contains "log_ka_706" "${HAPPY_LOG}" 'row_KA-706_'

LINT_LOGS=("${HAPPY_LOG}")
for plant in edited-truth private-file broken-equivalence changed-bundle missing-receipt; do
  PRC=0
  FROB_N28_KA_BUILD_FREE=1 E2E_LOGS_ROOT="${LOGS_ROOT}/plant_${plant}" E2E_SCRATCH_ROOT="${SCRATCH_ROOT}/plant_${plant}" \
    /bin/bash "${E2E_SCRIPT}" --plant "${plant}" >"${SCRATCH_BASE}/plant_${plant}.out" 2>&1 || PRC=$?
  PLOG="$(latest_log "plant_${plant}")"
  LINT_LOGS=("${LINT_LOGS[@]}" "${PLOG}")
  assert_eq "plant_${plant}_exits_1" "${PRC}" "1"
  python3 -I -B - "${PLOG}" "${plant}" <<'PY'
import json, pathlib, sys

events = [json.loads(line) for line in pathlib.Path(sys.argv[1]).read_text().splitlines()]
failures = [(e["name"], e["observed"], e["expected"]) for e in events
            if e["event"] == "assert" and e["status"] == "fail"]
assert failures == [(f"plant_{sys.argv[2]}_caught", "1", "0")], failures
assert events[-1]["event"] == "summary" and events[-1]["asserts_failed"] == 1
PY
  echo "  PASS: plant_${plant}_caught_in_log"
  PASS=$((PASS + 1))
done

E2E_TOOL="${FROB_E2E_TOOL:-${REPO_ROOT}/target/debug/frob-e2e}"
if [[ -x "${E2E_TOOL}" ]]; then
  for lf in "${LINT_LOGS[@]}"; do
    LRC=0
    "${E2E_TOOL}" lint "${lf}" >"${SCRATCH_BASE}/lint_$(basename "${lf}").out" 2>&1 || LRC=$?
    assert_eq "frob_e2e_lint_$(basename "${lf}")" "${LRC}" "0"
  done
fi

echo "atelier_ka_registry_test.sh: ${PASS} passed, ${FAIL} failed"
[[ "${FAIL}" -eq 0 ]]
