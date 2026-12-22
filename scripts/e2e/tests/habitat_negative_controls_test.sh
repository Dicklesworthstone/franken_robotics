#!/usr/bin/env bash
# Build-free self-test for scripts/e2e/habitat_negative_controls.sh (N19-CX).
# Bash 3.2 (macOS) and Linux compatible. Never deletes files or mutates tracked files (Rule 6).

set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)"
REPO_ROOT="$(cd "${SCRIPT_DIR}/../../.." && pwd -P)"
E2E_SCRIPT="${REPO_ROOT}/scripts/e2e/habitat_negative_controls.sh"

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

SCRATCH_BASE="${BIG_SCRATCH:-${TMPDIR:-/tmp}}/frob-n19cx-test-$$"
LOGS_ROOT="${SCRATCH_BASE}/logs"
SCRATCH_ROOT="${SCRATCH_BASE}/scratch"
mkdir -p "${LOGS_ROOT}" "${SCRATCH_ROOT}"

latest_log() {
  local sub="$1"
  local stamp
  stamp="$(cat "${LOGS_ROOT}/${sub}/habitat_negative_controls/LATEST")"
  printf '%s/%s/habitat_negative_controls/%s.ndjson' "${LOGS_ROOT}" "${sub}" "${stamp}"
}

assert_contains "header_bead" "${E2E_SCRIPT}" "bead=N19-CX"
assert_contains "header_gates" "${E2E_SCRIPT}" "gates=GATE-GAUNT-01,GATE-HAB-04"
assert_contains "header_plants" "${E2E_SCRIPT}" "plants=empty-plant,relabelled-design,rerun-disagrees-with-pilot,wrong-force-step,unallocated-number"

DRY_RC=0
E2E_LOGS_ROOT="${LOGS_ROOT}/dry" E2E_SCRATCH_ROOT="${SCRATCH_ROOT}/dry" \
  /bin/bash "${E2E_SCRIPT}" --dry-run >"${SCRATCH_BASE}/dry.out" 2>&1 || DRY_RC=$?
assert_eq "dry_run_exits_77" "${DRY_RC}" "77"

HAPPY_RC=0
FROB_N19_CX_BUILD_FREE=1 E2E_LOGS_ROOT="${LOGS_ROOT}/happy" E2E_SCRATCH_ROOT="${SCRATCH_ROOT}/happy" \
  /bin/bash "${E2E_SCRIPT}" >"${SCRATCH_BASE}/happy.out" 2>&1 || HAPPY_RC=$?
HAPPY_LOG="$(latest_log "happy")"
assert_eq "happy_exit_0" "${HAPPY_RC}" "0"
assert_contains "log_entries_20" "${HAPPY_LOG}" '"name":"entries_total"'
assert_contains "log_obligations_2" "${HAPPY_LOG}" '"name":"obligations_total"'
assert_contains "log_cx_184" "${HAPPY_LOG}" 'row_CX-184'
assert_contains "log_cx_581" "${HAPPY_LOG}" 'row_CX-581'

LINT_LOGS=("${HAPPY_LOG}")
for plant in empty-plant relabelled-design rerun-disagrees-with-pilot wrong-force-step unallocated-number; do
  PRC=0
  FROB_N19_CX_BUILD_FREE=1 E2E_LOGS_ROOT="${LOGS_ROOT}/plant_${plant}" E2E_SCRATCH_ROOT="${SCRATCH_ROOT}/plant_${plant}" \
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
# shellcheck source=scripts/e2e/habitat_negative_controls.sh
FROB_E2E_LIB_ONLY=1 source "${E2E_SCRIPT}"
SYN="${SCRATCH_BASE}/two_way"
_stage_scratch_tree "${REPO_ROOT}" "${SYN}"
mkdir -p "${SYN}/crates/frob-hab/src"
cat >"${SYN}/crates/frob-hab/Cargo.toml" <<'TOML'
[package]
name = "frob-hab"
version = "0.1.0"

[features]
planted = []
TOML
cat >"${SYN}/crates/frob-hab/src/planted.rs" <<'RS'
pub const CATALOG: Catalog = Catalog::new("frob-hab", &["cx-184"], &[]);
RS
cat >>"${SYN}/crates/frob-conformance/registry/controls.toml" <<'TOML'

[[control]]
id = "NC-9801"
seed = "CX-184"
gate = ["GATE-HAB-04"]
kind = "mutation"
target = "frob-hab::hab"
defect = "synthetic planted habitat defect"
expect = "caught"
feature = "cx-184"
due = "M2"
state = "runnable"

[[control]]
id = "NC-9802"
seed = "CX-185"
gate = ["GATE-HAB-04"]
kind = "mutation"
target = "N19a-01:cx-185"
defect = "synthetic unplanted habitat defect"
expect = "caught"
feature = "cx-185"
due = "M2"
state = "obligation"
TOML
SYN_RC=0
_audit_n19_cx_rows "${SYN}" "${REPO_ROOT}" >"${SYN}/ok.tsv" 2>"${SYN}/ok.err" || SYN_RC=$?
assert_eq "two_way_valid_controls_pass" "${SYN_RC}" "0"

cp "${SYN}/crates/frob-conformance/registry/controls.toml" "${SYN}/controls.good.toml"
python3 -B - "${SYN}/crates/frob-conformance/registry/controls.toml" <<'PY'
import pathlib, sys
p = pathlib.Path(sys.argv[1])
txt = p.read_text(encoding="utf-8")
i = txt.index('id = "NC-9802"')
s = txt.index('state = "obligation"', i)
p.write_text(txt[:s] + 'state = "runnable"' + txt[s + len('state = "obligation"'):], encoding="utf-8")
PY
SYN_RC=0
_audit_n19_cx_rows "${SYN}" "${REPO_ROOT}" >"${SYN}/bad1.out" 2>&1 || SYN_RC=$?
assert_eq "missing_plant_runnable_fails" "${SYN_RC}" "1"
assert_contains "missing_plant_runnable_diag" "${SYN}/bad1.out" "CX-185 NC-9802 unexpected runnable (expected obligation)"

cp "${SYN}/controls.good.toml" "${SYN}/crates/frob-conformance/registry/controls.toml"
python3 -B - "${SYN}/crates/frob-conformance/registry/controls.toml" <<'PY'
import pathlib, sys
p = pathlib.Path(sys.argv[1])
txt = p.read_text(encoding="utf-8")
i = txt.index('id = "NC-9801"')
s = txt.index('state = "runnable"', i)
p.write_text(txt[:s] + 'state = "obligation"' + txt[s + len('state = "runnable"'):], encoding="utf-8")
PY
SYN_RC=0
_audit_n19_cx_rows "${SYN}" "${REPO_ROOT}" >"${SYN}/bad2.out" 2>&1 || SYN_RC=$?
assert_eq "forgotten_promotion_fails" "${SYN_RC}" "1"
assert_contains "forgotten_promotion_diag" "${SYN}/bad2.out" "CX-184 NC-9801 unexpected obligation (expected runnable)"

echo "habitat_negative_controls_test.sh: ${PASS} passed, ${FAIL} failed"
[[ "${FAIL}" -eq 0 ]]
