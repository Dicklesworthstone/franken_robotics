#!/usr/bin/env bash
# Build-free self-test for scripts/e2e/traction_registry.sh (N18-KA, GATE-GAUNT-02).
# Exercises real live registries, isolated scratch plants, --dry-run, and real frob-e2e lint.
# Never modifies committed files or deletes files/dirs (Rule 6).
# Bash 3.2 (macOS) and Linux compatible.

set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)"
REPO_ROOT="$(cd "${SCRIPT_DIR}/../../.." && pwd -P)"
E2E_SCRIPT="${REPO_ROOT}/scripts/e2e/traction_registry.sh"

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

SCRATCH_BASE="${BIG_SCRATCH:-${TMPDIR:-/tmp}}/frob-n18ka-test-$$"
LOGS_ROOT="${SCRATCH_BASE}/logs"
SCRATCH_ROOT="${SCRATCH_BASE}/scratch"
mkdir -p "${LOGS_ROOT}" "${SCRATCH_ROOT}"

latest_log() {
  local sub="$1"
  local stamp
  stamp="$(cat "${LOGS_ROOT}/${sub}/traction_registry/LATEST")"
  printf '%s/%s/traction_registry/%s.ndjson' "${LOGS_ROOT}" "${sub}" "${stamp}"
}

assert_contains "header_bead" "${E2E_SCRIPT}" "bead=N18-KA"
assert_contains "header_milestone" "${E2E_SCRIPT}" "milestone=M1"
assert_contains "header_gates" "${E2E_SCRIPT}" "gates=GATE-GAUNT-02"
assert_contains "header_plants" "${E2E_SCRIPT}" "plants=deleted-row,edited-truth,tag-past-due"

DRY_RC=0
FROB_TRACTION_BUILD_FREE=0 E2E_LOGS_ROOT="${LOGS_ROOT}/dry" E2E_SCRATCH_ROOT="${SCRATCH_ROOT}/dry" \
  /bin/bash "${E2E_SCRIPT}" --dry-run --seed 71 >"${SCRATCH_BASE}/dry.out" 2>&1 || DRY_RC=$?
assert_eq "dry_run_exits_77" "${DRY_RC}" "77"
assert_contains "chapter_dispatch" "$SCRATCH_BASE/dry.out" "FROB_TEST_SEED=71 cargo test -p frob-conformance --test g1_known_answers -- ch:18"
assert_eq "direct_coverage" "$(awk '
  /^\[dry-run tier\]/ && $NF ~ /^KA-/ { if (seen[$NF]++) duplicate++; n++; targets[$(NF-2)]++ }
  END {print n, duplicate+0, targets["g0_laws"], targets["g1_known_answers"],
             targets["g2_parity"],targets["g3_metamorphic"],targets["g4_chaos"]}
' "$SCRATCH_BASE/dry.out")" "43 0 3 35 2 2 1"

HAPPY_RC=0
FROB_TRACTION_BUILD_FREE=1 E2E_LOGS_ROOT="${LOGS_ROOT}/happy" E2E_SCRATCH_ROOT="${SCRATCH_ROOT}/happy" \
  /bin/bash "${E2E_SCRIPT}" >"${SCRATCH_BASE}/happy.out" 2>&1 || HAPPY_RC=$?
HAPPY_LOG="$(latest_log "happy")"
assert_eq "happy_exit_0" "${HAPPY_RC}" "0"
assert_contains "log_rows_total_43" "${HAPPY_LOG}" '"name":"rows_total"'
assert_contains "log_gate_gaunt_02" "${HAPPY_LOG}" 'GATE-GAUNT-02'
assert_contains "log_ka_387" "${HAPPY_LOG}" 'row_KA-387_G1'
assert_contains "log_ka_425" "${HAPPY_LOG}" 'row_KA-425_G2'
assert_contains "log_ka_940" "${HAPPY_LOG}" 'row_KA-940_G1'
assert_contains "log_ka_943" "${HAPPY_LOG}" 'row_KA-943_G1'
assert_contains "log_immutability" "${HAPPY_LOG}" 'known_answers_sha256_unchanged'
assert_contains "rolling_carriers" "$HAPPY_LOG" "carrier=BD-033, N18b-01, BD-109 sites=host tolerance=to-set"
assert_eq "no_fixture_pass_credit" "$(jq -s '
  [.[]|select(.event=="assert" and (.name|startswith("row_KA-")))] |
  length==43 and (map(.ka)|unique|length)==43 and all(.[]; .status=="skip" and .observed=="[]")
' "$HAPPY_LOG")" true
assert_eq "no_unseeded_control_credit" "$(jq -s '
  [.[]|select(.event=="metric")]|map({key:.name,value:.value})|from_entries|
  .stated_controls==41 and .registered_controls==null and .pending_rows==43 and .measured_passes==0
' "$HAPPY_LOG")" true

LINT_LOGS=("${HAPPY_LOG}")
for plant in deleted-row edited-truth tag-past-due; do
  PRC=0
  FROB_TRACTION_BUILD_FREE=1 E2E_LOGS_ROOT="${LOGS_ROOT}/plant_${plant}" E2E_SCRATCH_ROOT="${SCRATCH_ROOT}/plant_${plant}" \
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

# Synthetic reader inputs stay in scratch and never enter a runner or gate.
# shellcheck source=scripts/e2e/traction_registry.sh
source "$E2E_SCRIPT"
python3 -I -B - "$SCRATCH_BASE" "$REPO_ROOT" <<'PY'
import json, pathlib, sys, tomllib
base, repo = map(pathlib.Path, sys.argv[1:])
registry = repo / "crates/frob-conformance/registry/known_answers.toml"
rows = {r["id"]: r for r in tomllib.loads(registry.read_text())["ka"]}
entries = []
overdue = 0
with (base / "seed.out").open("x") as out:
    for n in [*range(387,426), *range(940,944)]:
        key = f"KA-{n}"
        eligibility, nc = "eligible", f"NC-{9000+n}"
        if n in (398,424):
            eligibility, nc = "obligation: control", "none"
        if n in (390,407):
            eligibility = "obligation: tolerance"
        print("traction_seed", key, eligibility, nc, file=out, sep="\t")
        overdue += rows[key]["due"] <= "M3"
        for site in rows[key]["sites"]:
            entries.append(dict(id="ka:" + key + "@" + site, site=site, outcome="obligation"))
assert len(entries) == 88
chapter = dict(schema="frob.gauntlet.receipt/1", tier="G1", filter="ch:18", seed=71,
               entries=entries, gates=[dict(id="GATE-GAUNT-02", reduced=True, line="fail")],
               controls=[dict(id=nc, outcome="caught", gate="GATE-GAUNT-02") for nc in ("NC-0544","NC-0545")],
               counts=dict(known_answers=dict(due=43, unbound=0, skipped_sites=0, controls_missed=0,
                   obligations_due_by_m3=overdue)))
(base / "chapter.json").write_text(json.dumps(chapter))
PY
check_chapter() {
  local name=$1 edit=$2 rc=0
  jq "$edit" "$SCRATCH_BASE/chapter.json" >"$SCRATCH_BASE/$name.json"
  _audit_traction_rows "$REPO_ROOT" 1 "$SCRATCH_BASE/seed.out" "$SCRATCH_BASE/$name.json" 71 101 \
    >"$SCRATCH_BASE/$name.tsv" 2>"$SCRATCH_BASE/$name.err" || rc=$?
  if [[ $# == 2 ]]; then
    assert_eq "$name" "$rc" 0
  else
    assert_eq "$name" "$rc" 1
    assert_contains "$name diagnostic" "$SCRATCH_BASE/$name.err" "$3"
  fi
}
check_chapter obligations .
check_chapter missing 'del(.entries[0])' 'KA-387 missing site referee'
check_chapter duplicate '.entries += [.entries[0]]' 'repeated site ka:KA-387@referee'
check_chapter wrong_seed '.seed=72' 'wrong chapter receipt'
check_chapter missed_control '.controls[0].outcome="missed"' 'missing gate controls'
check_chapter false_pass '(.entries[] | select(.id=="ka:KA-390@host")).outcome="pass"' 'unsupported pass'
check_chapter fake_exit '.counts.known_answers.obligations_due_by_m3=0' 'unexplained chapter exit'

direct='{"schema":"frob.gauntlet.receipt/1","filter":"KA-390","tier":"G2","seed":71,
 "entries":[{"id":"ka:KA-390@host","site":"host","outcome":"pass","measured":{"value":"0.8342","threshold":"0.001"}}]}'
expected="$(jq -c '.entries' <<<"$direct")"
check_direct() {
  local rc=0
  jq "$2" <<<"$direct" >"$SCRATCH_BASE/direct.json"
  _compare_direct "$SCRATCH_BASE/direct.json" "$expected" KA-390 G2 71 || rc=$?
  assert_eq "$1" "$rc" "$3"
}
check_direct same_measurement . 0
check_direct changed_value '.entries[0].measured.value="0"' 1
check_direct changed_threshold '.entries[0].measured.threshold="0.01"' 1
check_direct duplicate_measurement '.entries += [.entries[0]]' 1
check_direct missing_measurement '.entries=[]' 1
check_direct wrong_tier '.tier="G1"' 1

echo "traction_registry_test.sh: ${PASS} passed, ${FAIL} failed"
[[ "${FAIL}" -eq 0 ]]
