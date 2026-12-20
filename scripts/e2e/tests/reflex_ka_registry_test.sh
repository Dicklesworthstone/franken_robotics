#!/usr/bin/env bash
# Build-free self-test for scripts/e2e/reflex_ka_registry.sh (N22-KA).
# Bash 3.2 (macOS) and Linux compatible. Never deletes files or mutates tracked files (Rule 6).

set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)"
REPO_ROOT="$(cd "${SCRIPT_DIR}/../../.." && pwd -P)"
E2E_SCRIPT="${REPO_ROOT}/scripts/e2e/reflex_ka_registry.sh"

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

SCRATCH_BASE="${BIG_SCRATCH:-${TMPDIR:-/tmp}}/frob-n22ka-test-$$"
LOGS_ROOT="${SCRATCH_BASE}/logs"
SCRATCH_ROOT="${SCRATCH_BASE}/scratch"
mkdir -p "${LOGS_ROOT}" "${SCRATCH_ROOT}"

latest_log() {
  local sub="$1"
  local stamp
  stamp="$(cat "${LOGS_ROOT}/${sub}/reflex_ka_registry/LATEST")"
  printf '%s/%s/reflex_ka_registry/%s.ndjson' "${LOGS_ROOT}" "${sub}" "${stamp}"
}

assert_contains "header_bead" "${E2E_SCRIPT}" "bead=N22-KA"
assert_contains "header_plants" "${E2E_SCRIPT}" "plants=edited-truth,deleted-row,swapped-controls"

DRY_RC=0
E2E_LOGS_ROOT="${LOGS_ROOT}/dry" E2E_SCRATCH_ROOT="${SCRATCH_ROOT}/dry" \
  /bin/bash "${E2E_SCRIPT}" --dry-run >"${SCRATCH_BASE}/dry.out" 2>&1 || DRY_RC=$?
assert_eq "dry_run_exits_77" "${DRY_RC}" "77"
assert_contains "dry_run_registry" "${SCRATCH_BASE}/dry.out" "test registry_check"
assert_contains "dry_run_reflex" "${SCRATCH_BASE}/dry.out" "test known_answers_reflex"
assert_contains "dry_run_cross_tier" "${SCRATCH_BASE}/dry.out" "test g1_known_answers -- ch:22"

HAPPY_RC=0
FROB_N22_KA_BUILD_FREE=1 E2E_LOGS_ROOT="${LOGS_ROOT}/happy" E2E_SCRATCH_ROOT="${SCRATCH_ROOT}/happy" \
  /bin/bash "${E2E_SCRIPT}" >"${SCRATCH_BASE}/happy.out" 2>&1 || HAPPY_RC=$?
HAPPY_LOG="$(latest_log "happy")"
if [ "${HAPPY_RC}" != 0 ]; then cat "${SCRATCH_BASE}/happy.out" >&2; fi
assert_eq "happy_exit_0" "${HAPPY_RC}" "0"
python3 -B - "${REPO_ROOT}" "${HAPPY_LOG}" <<'PY'
import json, pathlib, sys, tomllib
registry = pathlib.Path(sys.argv[1]) / "crates/frob-conformance/registry/known_answers.toml"
rows = [r for r in tomllib.loads(registry.read_text())["ka"] if "KA-553" <= r["id"] <= "KA-575"]
log = [json.loads(line) for line in pathlib.Path(sys.argv[2]).read_text().splitlines()]
metrics = {e["name"]: e["value"] for e in log if e["event"] == "metric"}
assert metrics["entries_total"] == len(rows) == 23
assert metrics["runner_executed"] == 0 and not any(k.startswith("runner_rows_") for k in metrics)
assert metrics["obligation_control_rows"] == sum(not r["control"]["nc"] for r in rows)
assert metrics["obligation_tolerance_rows"] == 2
assert metrics["eligible_rows"] == sum(bool(r["control"]["nc"]) and r["tolerance"]["kind"] != "to-set" for r in rows)
assert sum(r["control"]["text"] != "none stated" and r["tolerance"]["kind"] != "to-set" for r in rows) == 17
for row in rows:
    prefix = "row_{id}_{tier}_{due}_".format(**row)
    labels = [k[len(prefix):] for k in metrics if k.startswith(prefix)]
    assert len(labels) == 1, prefix
    assert ("control" in labels[0]) == (not row["control"]["nc"]), prefix
    assert ("tolerance" in labels[0]) == (row["tolerance"]["kind"] == "to-set"), prefix
assert metrics["plants_caught"] == log[-1]["controls_caught"] == 3
assert log[-1]["gates"] == [] and not log[-1]["gates_claimable"]
PY
assert_eq "all_row_metrics_and_summary" "$?" 0

LINT_LOGS=("${HAPPY_LOG}")
for plant in edited-truth deleted-row swapped-controls; do
  PRC=0
  FROB_N22_KA_BUILD_FREE=1 E2E_LOGS_ROOT="${LOGS_ROOT}/plant_${plant}" E2E_SCRATCH_ROOT="${SCRATCH_ROOT}/plant_${plant}" \
    /bin/bash "${E2E_SCRIPT}" --plant "${plant}" >"${SCRATCH_BASE}/plant_${plant}.out" 2>&1 || PRC=$?
  PLOG="$(latest_log "plant_${plant}")"
  LINT_LOGS=("${LINT_LOGS[@]}" "${PLOG}")
  assert_eq "plant_${plant}_exits_1" "${PRC}" "1"
  assert_contains "plant_${plant}_caught_in_log" "${PLOG}" \
    "\"name\":\"plant_${plant}_caught\",\"kind\":\"eq\",\"status\":\"fail\",\"observed\":\"1\",\"expected\":\"0\""
done

# Synthetic parser cases only. Never offer these to the harness as a tier run.
# Give one G1 row a measurement and one G5 row mixed pass/unbound sites.
# shellcheck source=scripts/e2e/reflex_ka_registry.sh
source "${E2E_SCRIPT}"
cases="${SCRATCH_BASE}/parser"
python3 -B - "${REPO_ROOT}" "${cases}" <<'PY'
import copy, json, pathlib, sys, tomllib
root, cases = map(pathlib.Path, sys.argv[1:])
path = pathlib.Path("crates/frob-conformance/registry/known_answers.toml")
(cases / path).parent.mkdir(parents=True)
raw = (root / path).read_text()
for rid in ("KA-553", "KA-557"):
    start = raw.index(f'id = "{rid}"')
    end = raw.index("\n[[ka]]", start)
    cell = raw[start:end].replace("nc = []", f'nc = ["test-{rid}"]')
    raw = raw[:start] + cell + raw[end:]
(cases / path).write_text(raw)
rows = [r for r in tomllib.loads(raw)["ka"] if r["section"].startswith("§22.") and r["due"] <= "M4"]
gate = "GATE-GAUNT-02"
controls = [dict(id=nc, gate=gate, outcome="caught") for nc in ("NC-0544", "NC-0545")]
entries = []
overdue = 0
for row in rows:
    key = row["id"] or row["slug"]
    active = bool(row["control"]["nc"]) and row["tolerance"]["kind"] != "to-set"
    if active:
        controls.extend(dict(id=nc, gate=row["owner"], outcome="caught") for nc in row["control"]["nc"])
    elif row["due"] <= "M3":
        overdue += 1
    for site in row["sites"]:
        entry = dict(id=f"ka:{key}@{site}", site=site, outcome="obligation")
        if active and key == "KA-557" and site == "strict":
            entry.update(outcome="unbound")
        elif active:
            entry.update(outcome="pass", measured=dict(value="test", threshold="test"))
        entries.append(entry)
active_rows = sum(bool(r["control"]["nc"]) and r["tolerance"]["kind"] != "to-set" for r in rows)
counts = dict(due=len(rows), eligible=active_rows, passed=active_rows-1, unbound=1, failed=0,
              obligations=len(rows)-active_rows, obligations_due_by_m3=overdue, conditional=0,
              skipped_sites=0, controls_run=len(controls), controls_caught=len(controls), controls_missed=0)
base = dict(schema="frob.gauntlet.receipt/1", filter="ch:22", tier="G1", seed=91, entries=entries,
            controls=controls, counts=dict(known_answers=counts), gates=[dict(id=gate, line="fail", reduced=True)])
for tag in ("complete", "missing", "duplicate", "missed", "wrong-total", "unmeasured", "failed"):
    case = copy.deepcopy(base)
    es = case["entries"]
    if tag == "missing": es.pop()
    if tag == "duplicate": es[-1] = es[0]
    if tag == "missed": case["controls"][0]["outcome"] = "missed"
    if tag == "wrong-total": case["counts"]["known_answers"]["passed"] += 1
    if tag == "unmeasured": next(e for e in es if e["outcome"] == "pass").pop("measured")
    if tag == "failed": es[0]["outcome"] = "fail"
    (cases / f"{tag}.json").write_text(json.dumps(case))
PY
_n22_tier_outcomes "${cases}" "${cases}/complete.json" 91 101 >"${cases}/parsed"
assert_eq "reflex_sites" "$(grep -c '^site_' "${cases}/parsed")" 27
assert_contains "mixed_row_unbound" "${cases}/parsed" $'runner_rows_unbound\t1'
assert_contains "strict_site_unbound" "${cases}/parsed" 'site_KA-557_G5_strict_unbound'
assert_contains "measured_site" "${cases}/parsed" 'site_KA-553_G1_referee_pass'
assert_contains "g2_obligation" "${cases}/parsed" 'site_KA-561_G2_referee_obligation'
for tag in missing duplicate missed wrong-total unmeasured failed wrong-exit wrong-seed; do
  fixture="${tag}"
  seed=91
  code=101
  case "${tag}" in
    wrong-exit) fixture=complete; code=0 ;;
    wrong-seed) fixture=complete; seed=92 ;;
  esac
  rc=0
  _n22_tier_outcomes "${cases}" "${cases}/${fixture}.json" "${seed}" "${code}" >"${cases}/${tag}.out" 2>&1 || rc=$?
  assert_eq "receipt_rejects_${tag}" "${rc}" 1
  assert_contains "receipt_diagnostic_${tag}" "${cases}/${tag}.out" "^FAIL: "
done

E2E_TOOL="${FROB_E2E_TOOL:-${REPO_ROOT}/target/debug/frob-e2e}"
if [[ -x "${E2E_TOOL}" ]]; then
  for lf in "${LINT_LOGS[@]}"; do
    LRC=0
    "${E2E_TOOL}" lint "${lf}" >"${SCRATCH_BASE}/lint_$(basename "${lf}").out" 2>&1 || LRC=$?
    assert_eq "frob_e2e_lint_$(basename "${lf}")" "${LRC}" "0"
  done
fi

echo "reflex_ka_registry_test.sh: ${PASS} passed, ${FAIL} failed"
[[ "${FAIL}" -eq 0 ]]
