#!/usr/bin/env bash
# Build-free self-test for scripts/e2e/skel_controls.sh (N14-CX).
# Bash 3.2 (macOS) and Linux compatible. Never deletes files or mutates tracked files (Rule 6).

set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)"
REPO_ROOT="$(cd "${SCRIPT_DIR}/../../.." && pwd -P)"
E2E_SCRIPT="${REPO_ROOT}/scripts/e2e/skel_controls.sh"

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

SCRATCH_BASE="${BIG_SCRATCH:-${TMPDIR:-/tmp}}/frob-n14cx-test-$$"
LOGS_ROOT="${SCRATCH_BASE}/logs"
SCRATCH_ROOT="${SCRATCH_BASE}/scratch"
mkdir -p "${LOGS_ROOT}" "${SCRATCH_ROOT}"

latest_log() {
  local sub="$1"
  local stamp
  stamp="$(cat "${LOGS_ROOT}/${sub}/skel_controls/LATEST")"
  printf '%s/%s/skel_controls/%s.ndjson' "${LOGS_ROOT}" "${sub}" "${stamp}"
}

assert_contains "header_bead" "${E2E_SCRIPT}" "bead=N14-CX"
assert_contains "header_gates" "${E2E_SCRIPT}" "gates=GATE-GAUNT-01,GATE-SKEL-04"
assert_contains "header_plants" "${E2E_SCRIPT}" "plants=deleted-entry,empty-plant,late-slug-past-due,boundary-not-control"

DRY_RC=0
FROB_N14_CX_BUILD_FREE=0 E2E_LOGS_ROOT="${LOGS_ROOT}/dry" E2E_SCRATCH_ROOT="${SCRATCH_ROOT}/dry" \
  /bin/bash "${E2E_SCRIPT}" --dry-run --seed 71 >"${SCRATCH_BASE}/dry.out" 2>&1 || DRY_RC=$?
assert_eq "dry_run_exits_77" "${DRY_RC}" "77"
assert_contains "dry_exact_chapter" "$SCRATCH_BASE/dry.out" 'FROB_TEST_SEED=71 .*--test g0_laws -- registry::skel_cx$'
assert_eq "two_seeds_and_join_one_private_root" "$(awk '
  /--test seed_(controls|join)/ {
    if ($3 !~ /^FROB_SEED_ROOT=.*\/work\/seeded$/ || (root && $3 != root)) bad++
    root=$3
    if (/--test seed_controls -- --ignored --exact seed /) passes++
    if (/--test seed_join /) joins++
    commands++
  }
  END {print (!bad && commands==3 && passes==2 && joins==1) ? "yes" : "no"}
' "$SCRATCH_BASE/dry.out")" yes

HAPPY_RC=0
FROB_N14_CX_BUILD_FREE=1 E2E_LOGS_ROOT="${LOGS_ROOT}/happy" E2E_SCRATCH_ROOT="${SCRATCH_ROOT}/happy" \
  /bin/bash "${E2E_SCRIPT}" >"${SCRATCH_BASE}/happy.out" 2>&1 || HAPPY_RC=$?
HAPPY_LOG="$(latest_log "happy")"
assert_eq "happy_exit_0" "${HAPPY_RC}" "0"
assert_contains "log_entries_13" "${HAPPY_LOG}" '"name":"entries_total"'
assert_contains "log_controls_total" "${HAPPY_LOG}" '"name":"controls_total"'
assert_contains "explicit_rust_skip" "$HAPPY_LOG" "build-free catalogue audit only"
assert_eq "real_catalogue_counts" "$(jq -s '
  map(select(.event=="metric")) | map({key:.name,value:.value}) | from_entries |
  .entries_total==13 and .plants_total==13 and .plants_caught==4 and
  (.controls_total + .controls_unseeded == 13) and
  .controls_never_seen_to_fail <= .controls_total
' "$HAPPY_LOG")" true
assert_contains "known_answers_untouched" "$HAPPY_LOG" 'known_answers_untouched'
assert_contains "log_cx_125" "${HAPPY_LOG}" 'row_CX-125'
assert_contains "log_cx_594" "${HAPPY_LOG}" 'row_CX-594'

LINT_LOGS=("${HAPPY_LOG}")
for plant in deleted-entry empty-plant late-slug-past-due boundary-not-control; do
  PRC=0
  FROB_N14_CX_BUILD_FREE=1 E2E_LOGS_ROOT="${LOGS_ROOT}/plant_${plant}" E2E_SCRATCH_ROOT="${SCRATCH_ROOT}/plant_${plant}" \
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

# Only exercise the history reader with these synthetic records. No command
# sees them as a live seed, and no test appends to the workspace history.
# shellcheck source=scripts/e2e/skel_controls.sh
source "$E2E_SCRIPT"
# Parser fixtures only. Take IDs from the Rust registration table so a
# removed or renamed law breaks the script's independently pinned list.
LAWS="$SCRATCH_BASE/synthetic-laws.json"
awk '/^pub fn extend\(/ {table=1} table' "$REPO_ROOT/crates/frob-conformance/tests/g0/skel_cx.rs" |
  grep -Eo 'registry::skel_cx::[[:alnum:]_]+' |
  jq -Rn '{entries: [inputs | {id:., outcome:"pass", measured:{value:"synthetic"}}]}' >"$LAWS"
assert_eq "chapter_receipt_complete" "$(_skel_law_receipt "$LAWS")" true
assert_eq "chapter_receipt_missing" "$(jq 'del(.entries[0])' "$LAWS" | _skel_law_receipt -)" false
assert_eq "chapter_receipt_duplicate" "$(jq '.entries[1]=.entries[0]' "$LAWS" | _skel_law_receipt -)" false
assert_eq "chapter_receipt_skipped" "$(jq '.entries[3].outcome="skip"' "$LAWS" | _skel_law_receipt -)" false
assert_eq "chapter_receipt_unmeasured" "$(jq 'del(.entries[7].measured)' "$LAWS" | _skel_law_receipt -)" false
TREE="$SCRATCH_BASE/history"
REG="crates/frob-conformance/registry"
_stage_scratch_tree "$REPO_ROOT" "$TREE" seed
for f in controls.toml known_answers.toml counterexamples.toml; do
  cmp "$REPO_ROOT/$REG/$f" "$TREE/$REG/$f"
  if [[ "$REPO_ROOT/$REG/$f" -ef "$TREE/$REG/$f" ]]; then
    echo "seeding would change the live $f" >&2
    exit 1
  fi
  assert_eq "private_$f" "$(test -f "$TREE/$REG/$f" && echo copied)" copied
done
assert_eq "staged_planted_catalog" "$(test -f "$TREE/crates/frob-lie/src/planted.rs" && echo copied)" copied
mkdir -p "$TREE/crates/frob-demo/src"
cat >"$TREE/crates/frob-demo/Cargo.toml" <<'TOML'
[package]
name = "frob-demo"
version = "0.1.0"

[features]
planted = []
TOML
cat >"$TREE/crates/frob-demo/src/planted.rs" <<'RS'
pub const CATALOG: Catalog = Catalog::new("frob-demo", &["cx-125", "cx-126"], &[]);
RS
cat >"$TREE/$REG/controls.toml" <<'TOML'
[[control]]
id = "NC-9000"
seed = "CX-125"
kind = "mutation"
target = "frob-demo::skel"
feature = "cx-125"
gate = ["GATE-SKEL-04", "GATE-SKEL-07"]
[[control]]
id = "NC-9001"
seed = "CX-126"
kind = "mutation"
target = "frob-demo::skel"
feature = "cx-126"
gate = ["GATE-SKEL-07"]
[[control]]
id = "NC-9004"
seed = "CX-128"
kind = "mutation"
target = "BD-077:cx-128"
feature = "cx-128"
gate = ["GATE-SKEL-06", "GATE-SKEL-09"]
state = "obligation"
TOML
cat >"$TREE/$REG/control_history.ndjson" <<'HISTORY'
{"id":"NC-9000","outcome":"caught"}
{"id":"NC-9001","outcome":"stale"}
{"id":"NC-9000","outcome":"missed"}
HISTORY
_audit_n14_cx_rows "$TREE" >"$TREE/rows.tsv"
assert_eq "last_miss_after_catch" "$(awk '$2=="CX-125"{print $6,$8,$9,$10}' "$TREE/rows.tsv")" "NC-9000 runnable missed 1"
assert_eq "stale_never_caught" "$(awk '$2=="CX-126"{print $6,$8,$9,$10}' "$TREE/rows.tsv")" "NC-9001 stale stale 0"
assert_eq "unplanted_obligation" "$(awk '$2=="CX-128"{print $6,$8,$9,$10}' "$TREE/rows.tsv")" "NC-9004 obligation never_run 0"
assert_eq "unseeded_distinct" "$(awk '$8=="unseeded"{n++} END{print n}' "$TREE/rows.tsv")" 10
BAD_RC=0
_audit_n14_cx_rows "$TREE" seed >"$TREE/missing.out" 2>&1 || BAD_RC=$?
assert_eq "missing_seed_fails" "$BAD_RC" 1
assert_contains "missing_seed_named" "$TREE/missing.out" "CX-127 expected one control, found 0"

# Two-way state check: missing plant marked runnable MUST fail; planted defect left obligation MUST fail.
cp "$TREE/$REG/controls.toml" "$TREE/controls.base.toml"
python3 -B - "$TREE/$REG/controls.toml" <<'PY'
import pathlib, sys
p = pathlib.Path(sys.argv[1])
txt = p.read_text(encoding="utf-8")
old = 'id = "NC-9004"\nseed = "CX-128"\nkind = "mutation"\ntarget = "BD-077:cx-128"\nfeature = "cx-128"\ngate = ["GATE-SKEL-06", "GATE-SKEL-09"]\nstate = "obligation"'
new = old.replace('state = "obligation"', 'state = "runnable"')
assert old in txt
p.write_text(txt.replace(old, new, 1), encoding="utf-8")
PY
BAD_RC=0
_audit_n14_cx_rows "$TREE" >"$TREE/missing_plant.out" 2>&1 || BAD_RC=$?
assert_eq "missing_plant_runnable_fails" "$BAD_RC" 1
assert_contains "missing_plant_runnable_named" "$TREE/missing_plant.out" "CX-128 NC-9004 unexpected runnable (expected obligation)"

cp "$TREE/controls.base.toml" "$TREE/$REG/controls.toml"
python3 -B - "$TREE/$REG/controls.toml" <<'PY'
import pathlib, sys
p = pathlib.Path(sys.argv[1])
txt = p.read_text(encoding="utf-8")
old = 'id = "NC-9000"\nseed = "CX-125"\nkind = "mutation"\ntarget = "frob-demo::skel"\nfeature = "cx-125"\ngate = ["GATE-SKEL-04", "GATE-SKEL-07"]'
new = old + '\nstate = "obligation"'
assert old in txt
p.write_text(txt.replace(old, new, 1), encoding="utf-8")
PY
BAD_RC=0
_audit_n14_cx_rows "$TREE" >"$TREE/forgotten_promo.out" 2>&1 || BAD_RC=$?
assert_eq "forgotten_promotion_fails" "$BAD_RC" 1
assert_contains "forgotten_promotion_named" "$TREE/forgotten_promo.out" "CX-125 NC-9000 unexpected obligation (expected runnable)"

cp "$TREE/controls.base.toml" "$TREE/$REG/controls.toml"
cat >>"$TREE/$REG/controls.toml" <<'TOML'
[[control]]
id = "NC-9002"
seed = "CX-125"
kind = "mutation"
target = "frob-demo::skel"
feature = "cx-125"
gate = ["GATE-SKEL-04", "GATE-SKEL-07"]
[[control]]
id = "NC-9003"
seed = "CX-127"
kind = "mutation"
target = "N14a-07:cx-127"
feature = "cx-127"
gate = ["GATE-SKEL-07"]
state = "obligation"
TOML
BAD_RC=0
_audit_n14_cx_rows "$TREE" >"$TREE/wrong.out" 2>&1 || BAD_RC=$?
assert_eq "duplicate_and_bad_gate_fail" "$BAD_RC" 1
assert_contains "duplicate_named" "$TREE/wrong.out" "CX-125 expected one control, found 2"
assert_contains "unrelated_gate_rejected" "$TREE/wrong.out" "CX-127 NC-9003 unresolved gates"

echo "skel_controls_test.sh: ${PASS} passed, ${FAIL} failed"
[[ "${FAIL}" -eq 0 ]]
