#!/usr/bin/env bash
# Build-free self-test for scripts/e2e/sinew_cx_registry.sh (N15-CX).
# Bash 3.2 (macOS) and Linux compatible. Never deletes files or mutates tracked files (Rule 6).

set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)"
REPO_ROOT="$(cd "${SCRIPT_DIR}/../../.." && pwd -P)"
E2E_SCRIPT="${REPO_ROOT}/scripts/e2e/sinew_cx_registry.sh"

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

SCRATCH_BASE="${BIG_SCRATCH:-${TMPDIR:-/tmp}}/frob-n15cx-test-$$"
LOGS_ROOT="${SCRATCH_BASE}/logs"
SCRATCH_ROOT="${SCRATCH_BASE}/scratch"
mkdir -p "${LOGS_ROOT}" "${SCRATCH_ROOT}"

latest_log() {
  local sub="$1"
  local stamp
  stamp="$(cat "${LOGS_ROOT}/${sub}/sinew_cx_registry/LATEST")"
  printf '%s/%s/sinew_cx_registry/%s.ndjson' "${LOGS_ROOT}" "${sub}" "${stamp}"
}

assert_contains "header_bead" "${E2E_SCRIPT}" "bead=N15-CX"
assert_contains "header_gates" "${E2E_SCRIPT}" "gates=GATE-GAUNT-01,GATE-SINEW-08"
assert_contains "header_plants" "${E2E_SCRIPT}" "plants=deleted-entry,empty-plant,late-tag-past-due,boundary-not-control"

DRY_RC=0
E2E_LOGS_ROOT="${LOGS_ROOT}/dry" E2E_SCRATCH_ROOT="${SCRATCH_ROOT}/dry" \
  /bin/bash "${E2E_SCRIPT}" --dry-run >"${SCRATCH_BASE}/dry.out" 2>&1 || DRY_RC=$?
assert_eq "dry_run_exits_77" "${DRY_RC}" "77"

HAPPY_RC=0
FROB_N15_CX_BUILD_FREE=1 E2E_LOGS_ROOT="${LOGS_ROOT}/happy" E2E_SCRATCH_ROOT="${SCRATCH_ROOT}/happy" \
  /bin/bash "${E2E_SCRIPT}" >"${SCRATCH_BASE}/happy.out" 2>&1 || HAPPY_RC=$?
HAPPY_LOG="$(latest_log "happy")"
assert_eq "happy_exit_0" "${HAPPY_RC}" "0"
assert_contains "log_entries_13" "${HAPPY_LOG}" '"name":"entries_total"'
assert_contains "log_controls_15" "${HAPPY_LOG}" '"name":"controls_total"'
assert_contains "log_obligation_1" "${HAPPY_LOG}" '"name":"controls_obligation"'
assert_contains "log_cx_135" "${HAPPY_LOG}" 'row_CX-135'
assert_contains "log_cx_598" "${HAPPY_LOG}" 'row_CX-598'

LINT_LOGS=("${HAPPY_LOG}")
for plant in deleted-entry empty-plant late-tag-past-due boundary-not-control; do
  PRC=0
  FROB_N15_CX_BUILD_FREE=1 E2E_LOGS_ROOT="${LOGS_ROOT}/plant_${plant}" E2E_SCRATCH_ROOT="${SCRATCH_ROOT}/plant_${plant}" \
    /bin/bash "${E2E_SCRIPT}" --plant "${plant}" >"${SCRATCH_BASE}/plant_${plant}.out" 2>&1 || PRC=$?
  PLOG="$(latest_log "plant_${plant}")"
  LINT_LOGS=("${LINT_LOGS[@]}" "${PLOG}")
  assert_eq "plant_${plant}_exits_1" "${PRC}" "1"
  assert_contains "plant_${plant}_caught_in_log" "${PLOG}" "plant_${plant}_caught"
done

E2E_TOOL="${FROB_E2E_TOOL:-${REPO_ROOT}/target/debug/frob-e2e}"
if [[ -x "${E2E_TOOL}" ]]; then
  for lf in "${LINT_LOGS[@]}"; do
    LRC=0
    "${E2E_TOOL}" lint "${lf}" >"${SCRATCH_BASE}/lint_$(basename "${lf}").out" 2>&1 || LRC=$?
    assert_eq "frob_e2e_lint_$(basename "${lf}")" "${LRC}" "0"
  done
fi

# Two-way control state audit against synthetic planted catalog + controls.toml.
# shellcheck source=scripts/e2e/sinew_cx_registry.sh
FROB_E2E_LIB_ONLY=1 source "${E2E_SCRIPT}"
SYN="${SCRATCH_BASE}/two_way"
_stage_scratch_tree "${REPO_ROOT}" "${SYN}"
mkdir -p "${SYN}/crates/frob-sinew/src"
cat >"${SYN}/crates/frob-sinew/Cargo.toml" <<'TOML'
[package]
name = "frob-sinew"
version = "0.1.0"

[features]
planted = []
TOML
cat >"${SYN}/crates/frob-sinew/src/planted.rs" <<'RS'
pub const CATALOG: Catalog = Catalog::new("frob-sinew", &["mutant-gear-single-eta"], &[]);
RS
cat >>"${SYN}/crates/frob-conformance/registry/controls.toml" <<'TOML'

[[control]]
id = "NC-9701"
seed = "CX-135"
gate = ["GATE-SINEW-08"]
kind = "mutation"
target = "frob-sinew::gear"
defect = "synthetic planted sinew defect"
expect = "caught"
feature = "mutant-gear-single-eta"
due = "M1"
state = "runnable"

[[control]]
id = "NC-9702"
seed = "CX-137"
gate = ["GATE-SINEW-08"]
kind = "mutation"
target = "N15a-14:mutant-thermal-slope-estimate"
defect = "synthetic unplanted sinew defect"
expect = "caught"
feature = "mutant-thermal-slope-estimate"
due = "M1"
state = "obligation"
TOML
SYN_RC=0
_audit_n15_cx_rows "${SYN}" "${REPO_ROOT}" >"${SYN}/ok.tsv" 2>"${SYN}/ok.err" || SYN_RC=$?
assert_eq "two_way_valid_controls_pass" "${SYN_RC}" "0"

cp "${SYN}/crates/frob-conformance/registry/controls.toml" "${SYN}/controls.good.toml"
python3 -B - "${SYN}/crates/frob-conformance/registry/controls.toml" <<'PY'
import pathlib, sys
p = pathlib.Path(sys.argv[1])
txt = p.read_text(encoding="utf-8")
i = txt.index('id = "NC-9702"')
s = txt.index('state = "obligation"', i)
p.write_text(txt[:s] + 'state = "runnable"' + txt[s + len('state = "obligation"'):], encoding="utf-8")
PY
SYN_RC=0
_audit_n15_cx_rows "${SYN}" "${REPO_ROOT}" >"${SYN}/bad1.out" 2>&1 || SYN_RC=$?
assert_eq "missing_plant_runnable_fails" "${SYN_RC}" "1"
assert_contains "missing_plant_runnable_diag" "${SYN}/bad1.out" "CX-137 NC-9702 unexpected runnable (expected obligation)"

cp "${SYN}/controls.good.toml" "${SYN}/crates/frob-conformance/registry/controls.toml"
python3 -B - "${SYN}/crates/frob-conformance/registry/controls.toml" <<'PY'
import pathlib, sys
p = pathlib.Path(sys.argv[1])
txt = p.read_text(encoding="utf-8")
i = txt.index('id = "NC-9701"')
s = txt.index('state = "runnable"', i)
p.write_text(txt[:s] + 'state = "obligation"' + txt[s + len('state = "runnable"'):], encoding="utf-8")
PY
SYN_RC=0
_audit_n15_cx_rows "${SYN}" "${REPO_ROOT}" >"${SYN}/bad2.out" 2>&1 || SYN_RC=$?
assert_eq "forgotten_promotion_fails" "${SYN_RC}" "1"
assert_contains "forgotten_promotion_diag" "${SYN}/bad2.out" "CX-135 NC-9701 unexpected obligation (expected runnable)"

echo "sinew_cx_registry_test.sh: ${PASS} passed, ${FAIL} failed"
[[ "${FAIL}" -eq 0 ]]
