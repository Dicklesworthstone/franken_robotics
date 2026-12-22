#!/usr/bin/env bash
# Build-free self-test for scripts/e2e/traction_controls.sh (N18-CX).
# Bash 3.2 (macOS) and Linux compatible. Never deletes files or mutates tracked files (Rule 6).

set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)"
REPO_ROOT="$(cd "${SCRIPT_DIR}/../../.." && pwd -P)"
E2E_SCRIPT="${REPO_ROOT}/scripts/e2e/traction_controls.sh"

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

SCRATCH_BASE="${BIG_SCRATCH:-${TMPDIR:-/tmp}}/frob-n18cx-test-$$"
LOGS_ROOT="${SCRATCH_BASE}/logs"
SCRATCH_ROOT="${SCRATCH_BASE}/scratch"
mkdir -p "${LOGS_ROOT}" "${SCRATCH_ROOT}"

latest_log() {
  local sub="$1"
  local stamp
  stamp="$(cat "${LOGS_ROOT}/${sub}/traction_controls/LATEST")"
  printf '%s/%s/traction_controls/%s.ndjson' "${LOGS_ROOT}" "${sub}" "${stamp}"
}

assert_contains "header_bead" "${E2E_SCRIPT}" "bead=N18-CX"
assert_contains "header_gates" "${E2E_SCRIPT}" "gates=GATE-GAUNT-01,GATE-TRAC-06"
assert_contains "header_plants" "${E2E_SCRIPT}" "plants=no-carrier,empty-control-kind,relabelled-design,rerun-disagrees-with-pilot,unallocated-number"

DRY_RC=0
FROB_N18_CX_BUILD_FREE=0 E2E_LOGS_ROOT="${LOGS_ROOT}/dry" E2E_SCRATCH_ROOT="${SCRATCH_ROOT}/dry" \
  /bin/bash "${E2E_SCRIPT}" --dry-run --seed 71 >"${SCRATCH_BASE}/dry.out" 2>&1 || DRY_RC=$?
assert_eq "dry_run_exits_77" "${DRY_RC}" "77"
assert_eq "seeds_and_join_share_private_tree" "$(awk '
  /--test seed_(controls|join)/ {
    if ($3 !~ /^FROB_SEED_ROOT=.*\/work\/seeded$/ || (root && $3 != root)) bad++
    root=$3
    if (/--test seed_controls -- --ignored --exact seed /) seeds++
    if (/--test seed_join /) joins++
    total++
  }
  END {print (!bad && total==3 && seeds==2 && joins==1) ? "yes" : "no"}
' "$SCRATCH_BASE/dry.out")" yes

HAPPY_RC=0
FROB_N18_CX_BUILD_FREE=1 E2E_LOGS_ROOT="${LOGS_ROOT}/happy" E2E_SCRATCH_ROOT="${SCRATCH_ROOT}/happy" \
  /bin/bash "${E2E_SCRIPT}" >"${SCRATCH_BASE}/happy.out" 2>&1 || HAPPY_RC=$?
HAPPY_LOG="$(latest_log "happy")"
assert_eq "happy_exit_0" "${HAPPY_RC}" "0"
assert_contains "log_entries_21" "${HAPPY_LOG}" '"name":"entries_total"'
assert_contains "log_cx_167" "${HAPPY_LOG}" 'row_CX-167'
assert_contains "log_cx_585" "${HAPPY_LOG}" 'row_CX-585'
assert_contains "explicit_rust_skip" "$HAPPY_LOG" "build-free catalogue audit only"
assert_contains "known_answers_untouched" "$HAPPY_LOG" "known_answers_untouched"
assert_eq "catalogue_and_control_counts" "$(jq -s '
  map(select(.event=="metric")) | map({key:.name,value:.value}) | from_entries |
  .entries_total==21 and .plants_caught==5 and (.open_findings | type == "number")
    and (.controls_total + .controls_unseeded == 22)
    and (.controls_runnable + .controls_obligations + .controls_stale == .controls_total)
' "$HAPPY_LOG")" true

LINT_LOGS=("${HAPPY_LOG}")
for plant in no-carrier empty-control-kind relabelled-design rerun-disagrees-with-pilot unallocated-number; do
  PRC=0
  FROB_N18_CX_BUILD_FREE=1 E2E_LOGS_ROOT="${LOGS_ROOT}/plant_${plant}" E2E_SCRATCH_ROOT="${SCRATCH_ROOT}/plant_${plant}" \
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

# Exercise the reader on synthetic NCs. These fixtures never go through
# the runner or into the live registries or gate history.
# shellcheck source=scripts/e2e/traction_controls.sh
source "$E2E_SCRIPT"
TREE="$SCRATCH_BASE/synthetic"
REG=crates/frob-conformance/registry
_stage_scratch_tree "$REPO_ROOT" "$TREE" seed
for f in controls.toml counterexamples.toml known_answers.toml seed_map.toml seed_findings.toml control_history.ndjson; do
  cmp "$REPO_ROOT/$REG/$f" "$TREE/$REG/$f"
  if [[ "$REPO_ROOT/$REG/$f" -ef "$TREE/$REG/$f" ]]; then
    echo "seeding would change the live $f" >&2
    exit 1
  fi
done

assert_eq "staged_planted_catalog" "$(test -f "$TREE/crates/frob-lie/src/planted.rs" && echo copied)" copied

# Stage a synthetic crate catalog inside TREE so two-way state auditing is tested
# in isolation against known planted and unplanted defects.
mkdir -p "$TREE/crates/frob-demo/src"
cat >"$TREE/crates/frob-demo/Cargo.toml" <<'TOML'
[package]
name = "frob-demo"
version = "0.1.0"

[features]
planted = []
TOML
cat >"$TREE/crates/frob-demo/src/planted.rs" <<'RS'
pub const CATALOG: Catalog = Catalog::new(
    "frob-demo",
    &["cx-169", "margin-base-only", "mutant-backlash-deadzone"],
    &[],
);
RS

cat >"$TREE/$REG/controls.toml" <<'TOML'
[[control]]
id = "NC-9000"
seed = "CX-169"
gate = ["GATE-TRAC-06"]
kind = "mutation"
target = "frob-demo::traction"
feature = "cx-169"
[[control]]
id = "NC-9001"
seed = "CX-169"
gate = ["GATE-TRAC-03"]
kind = "mutation"
target = "frob-demo::traction"
feature = "margin-base-only"
[[control]]
id = "NC-9002"
seed = "CX-182"
gate = ["INT-FSIM-05"]
kind = "planted-input"
target = "BD-033:cx-182"
fixture = "cx-182"
state = "obligation"
[[control]]
id = "NC-9003"
seed = "CX-172"
gate = ["GATE-TRAC-04", "GATE-SINEW-04"]
kind = "mutation"
target = "frob-demo::traction"
feature = "mutant-backlash-deadzone"
[[control]]
id = "NC-9004"
seed = "CX-167"
gate = ["GATE-TRAC-07"]
kind = "mutation"
target = "N18a-03:cx-167"
feature = "cx-167"
state = "obligation"
[[control]]
id = "NC-9005"
seed = "CX-170"
gate = ["GATE-TRAC-07"]
kind = "planted-design"
target = "BD-232:cx-170"
fixture = "cx-170"
state = "obligation"
TOML
cat >"$TREE/$REG/seed_findings.toml" <<'TOML'
[[finding]]
entry = "CX-172"
reason = "rule-without-gate"
disposition = ""
[[finding]]
entry = "CX-167"
reason = "rule-without-gate"
disposition = "gate-added"
TOML
fixture_seed_map() {
  cat >"$TREE/$REG/seed_map.toml" <<TOML
[[entry]]
seed = "CX-169"
plant = "N18a-13:cx-169"
nc = "$1"
[[entry]]
seed = "CX-169"
plant = "BD-166:margin-base-only-endpoint-only-thin"
nc = "$2"
[[entry]]
seed = "CX-182"
plant = "BD-033:cx-182"
nc = "NC-9002"
[[entry]]
seed = "CX-172"
plant = "BD-084:mutant-backlash-deadzone"
nc = "NC-9003"
[[entry]]
seed = "CX-167"
plant = "N18a-03:cx-167"
nc = "NC-9004"
[[entry]]
seed = "CX-170"
plant = "BD-232:cx-170"
nc = "NC-9005"
TOML
}
fixture_seed_map NC-9000 NC-9001
cat >"$TREE/$REG/control_history.ndjson" <<'HISTORY'
{"id":"NC-9000","gate":"GATE-TRAC-06","outcome":"caught"}
{"id":"NC-9001","gate":"GATE-TRAC-03","outcome":"stale"}
{"id":"NC-9000","gate":"GATE-TRAC-06","outcome":"missed"}
{"id":"NC-9003","gate":"GATE-TRAC-04","outcome":"stale"}
{"id":"NC-9003","gate":"GATE-SINEW-04","outcome":"caught"}
HISTORY
_audit_n18_cx_rows "$TREE" >"$TREE/rows.tsv"
assert_eq "only_open_findings" "$(awk '$1=="FINDING"{print $2,$3}' "$TREE/rows.tsv")" "CX-172 rule-without-gate"
assert_eq "one_control_two_gate_histories" "$(awk '$4=="NC-9003"{print $5,$6,$7}' "$TREE/rows.tsv")" \
  "GATE-SINEW-04,GATE-TRAC-04 stale caught,stale"
assert_eq "latest_transactional_outcome" "$(awk '$4=="NC-9000"{print $3,$5,$6,$7}' "$TREE/rows.tsv")" \
  "N18a-13:cx-169 GATE-TRAC-06 runnable missed"
assert_eq "separate_lockstep_history" "$(awk '$4=="NC-9001"{print $5,$6,$7}' "$TREE/rows.tsv")" \
  "GATE-TRAC-03 stale stale"
assert_eq "rolling_unverified_obligation" "$(awk '$4=="NC-9002"{print $2,$6,$7}' "$TREE/rows.tsv")" \
  "CX-182 obligation never_run"
assert_eq "unplanted_mutation_obligation" "$(awk '$4=="NC-9004"{print $2,$6,$7}' "$TREE/rows.tsv")" \
  "CX-167 obligation never_run"
assert_eq "missing_fixture_design_obligation" "$(awk '$4=="NC-9005"{print $2,$6,$7}' "$TREE/rows.tsv")" \
  "CX-170 obligation never_run"
expect_bad_map() {
  local rc=0
  _audit_n18_cx_rows "$TREE" "$1" >"$TREE/$2.out" 2>&1 || rc=$?
  assert_eq "$2" "$rc" 1
  assert_contains "$2 diagnostic" "$TREE/$2.out" "$3"
}
expect_bad_map seed incomplete "CX-168 expected 1 control(s), found 0"

# Two-way state check: missing plant marked runnable MUST fail; planted defect left obligation MUST fail.
cp "$TREE/$REG/controls.toml" "$TREE/controls.good.toml"
python3 -B - "$TREE/$REG/controls.toml" <<'PY'
import pathlib, sys
p = pathlib.Path(sys.argv[1])
txt = p.read_text(encoding="utf-8")
old = 'id = "NC-9004"\nseed = "CX-167"\ngate = ["GATE-TRAC-07"]\nkind = "mutation"\ntarget = "N18a-03:cx-167"\nfeature = "cx-167"\nstate = "obligation"'
new = old.replace('state = "obligation"', 'state = "runnable"')
assert old in txt
p.write_text(txt.replace(old, new, 1), encoding="utf-8")
PY
expect_bad_map audit missing_plant_runnable "CX-167 NC-9004 unexpected runnable (expected obligation)"

cp "$TREE/controls.good.toml" "$TREE/$REG/controls.toml"
python3 -B - "$TREE/$REG/controls.toml" <<'PY'
import pathlib, sys
p = pathlib.Path(sys.argv[1])
txt = p.read_text(encoding="utf-8")
old = 'id = "NC-9000"\nseed = "CX-169"\ngate = ["GATE-TRAC-06"]\nkind = "mutation"\ntarget = "frob-demo::traction"\nfeature = "cx-169"'
new = old + '\nstate = "obligation"'
assert old in txt
p.write_text(txt.replace(old, new, 1), encoding="utf-8")
PY
expect_bad_map audit forgotten_promotion "CX-169 NC-9000 unexpected obligation (expected runnable)"

cp "$TREE/controls.good.toml" "$TREE/$REG/controls.toml"
fixture_seed_map NC-9001 NC-9000
expect_bad_map audit swapped "CX-169 N18a-13:cx-169 NC-9001 wrong gates"
fixture_seed_map NC-9000 NC-9000
expect_bad_map audit reused "needs a distinct NC"

echo "traction_controls_test.sh: ${PASS} passed, ${FAIL} failed"
[[ "${FAIL}" -eq 0 ]]
