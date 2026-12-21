#!/usr/bin/env bash
# Build-free self-test for scripts/e2e/ka_safe.sh (N37-KA).
# Bash 3.2 (macOS) and Linux compatible. Never deletes files or mutates tracked files (Rule 6).

set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)"
REPO_ROOT="$(cd "${SCRIPT_DIR}/../../.." && pwd -P)"
E2E_SCRIPT="${REPO_ROOT}/scripts/e2e/ka_safe.sh"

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

SCRATCH_BASE="${BIG_SCRATCH:-${TMPDIR:-/tmp}}/frob-n37ka-test-$$"
LOGS_ROOT="${SCRATCH_BASE}/logs"
SCRATCH_ROOT="${SCRATCH_BASE}/scratch"
mkdir -p "${LOGS_ROOT}" "${SCRATCH_ROOT}"

latest_log() {
  local sub="$1"
  local stamp
  stamp="$(cat "${LOGS_ROOT}/${sub}/ka_safe/LATEST")"
  printf '%s/%s/ka_safe/%s.ndjson' "${LOGS_ROOT}" "${sub}" "${stamp}"
}

assert_contains "header_bead" "${E2E_SCRIPT}" "bead=N37-KA"
assert_contains "header_gates" "${E2E_SCRIPT}" "gates=GATE-GAUNT-02,GATE-SAFE-01"
assert_contains "header_plants" "${E2E_SCRIPT}" "plants=duplicate-id,private-file,stale-tag,missing-control"

DRY_RC=0
E2E_LOGS_ROOT="${LOGS_ROOT}/dry" E2E_SCRATCH_ROOT="${SCRATCH_ROOT}/dry" \
  /bin/bash "${E2E_SCRIPT}" --dry-run >"${SCRATCH_BASE}/dry.out" 2>&1 || DRY_RC=$?
assert_eq "dry_run_exits_77" "${DRY_RC}" "77"
assert_contains "dry_run_unit" "${SCRATCH_BASE}/dry.out" "test ka_registry_safe"
assert_contains "dry_run_cross_tier" "${SCRATCH_BASE}/dry.out" "test g1_known_answers -- ch:37"

HAPPY_RC=0
FROB_N37_KA_BUILD_FREE=1 E2E_LOGS_ROOT="${LOGS_ROOT}/happy" E2E_SCRATCH_ROOT="${SCRATCH_ROOT}/happy" \
  /bin/bash "${E2E_SCRIPT}" --milestone M1 >"${SCRATCH_BASE}/happy.out" 2>&1 || HAPPY_RC=$?
HAPPY_LOG="$(latest_log "happy")"
if [ "${HAPPY_RC}" != 0 ]; then cat "${SCRATCH_BASE}/happy.out" >&2; fi
assert_eq "happy_exit_0" "${HAPPY_RC}" "0"

python3 -B - "${REPO_ROOT}" "${HAPPY_LOG}" <<'PY'
import json, pathlib, sys, tomllib
registry = pathlib.Path(sys.argv[1]) / "crates/frob-conformance/registry/known_answers.toml"
rows = [
    r for r in tomllib.loads(registry.read_text(encoding="utf-8"))["ka"]
    if r.get("section", "").startswith("§37.") or r.get("section", "").strip() == "§37"
]
log = [json.loads(line) for line in pathlib.Path(sys.argv[2]).read_text(encoding="utf-8").splitlines()]
metrics = {e["name"]: e["value"] for e in log if e["event"] == "metric"}
assert metrics["entries_total"] == len(rows) == 24
assert metrics["due_at_milestone"] == sum(int(r["due"][1:]) <= 1 for r in rows) == 8
assert metrics["not_yet_due_rows"] == 16
assert metrics["runner_executed"] == 0 and not any(k.startswith("runner_rows_") for k in metrics)
for row in rows:
    due_state = "due" if int(row["due"][1:]) <= 1 else f"not-yet-due:{row['due']}"
    prefix = f"row_{row['id']}_{row['tier']}_{row['due']}_{due_state}_"
    labels = [k[len(prefix):] for k in metrics if k.startswith(prefix)]
    assert len(labels) == 1, prefix
    assert ("control" in labels[0]) == (not row["control"]["nc"]), prefix
# Ensure no tautological row_KA-* equality assertions remain.
taut = [e for e in log if e["event"] == "assert" and e.get("name", "").startswith("row_KA-")]
assert not taut, f"unexpected tautological row asserts: {taut}"
assert metrics["plants_caught"] == 4
PY
assert_eq "all_row_metrics_and_no_tautology" "$?" "0"

LINT_LOGS=("${HAPPY_LOG}")
for plant in duplicate-id private-file stale-tag missing-control; do
  PRC=0
  FROB_N37_KA_BUILD_FREE=1 E2E_LOGS_ROOT="${LOGS_ROOT}/plant_${plant}" E2E_SCRATCH_ROOT="${SCRATCH_ROOT}/plant_${plant}" \
    /bin/bash "${E2E_SCRIPT}" --plant "${plant}" >"${SCRATCH_BASE}/plant_${plant}.out" 2>&1 || PRC=$?
  PLOG="$(latest_log "plant_${plant}")"
  LINT_LOGS=("${LINT_LOGS[@]}" "${PLOG}")
  assert_eq "plant_${plant}_exits_1" "${PRC}" "1"
  assert_contains "plant_${plant}_caught_in_log" "${PLOG}" "plant_${plant}_caught"
done

# Synthetic parser cases only (exercise _n37_tier_outcomes in isolation).
# shellcheck source=scripts/e2e/ka_safe.sh
source "${E2E_SCRIPT}"
cases="${SCRATCH_BASE}/parser"
python3 -B - "${REPO_ROOT}" "${cases}" <<'PY'
import copy, json, pathlib, sys, tomllib
root, cases = map(pathlib.Path, sys.argv[1:])
path = pathlib.Path("crates/frob-conformance/registry/known_answers.toml")
(cases / path).parent.mkdir(parents=True)
raw_live = (root / path).read_text(encoding="utf-8")
(cases / path).write_text(raw_live, encoding="utf-8")

# 1. Pure M1 obligation receipt (matches current live tree at M1: exit 0, reduced pass).
m1_rows = [
    r for r in tomllib.loads(raw_live)["ka"]
    if (r.get("section", "").startswith("§37.") or r.get("section", "").strip() == "§37")
    and int(r["due"][1:]) <= 1
]
gate = "GATE-GAUNT-02"
base_ctrls = [dict(id=nc, gate=gate, outcome="caught") for nc in ("NC-0544", "NC-0545")]
m1_entries = [
    dict(id=f"ka:{r['id']}@{s}", site=s, outcome="obligation")
    for r in m1_rows for s in r["sites"]
]
m1_counts = dict(
    due=len(m1_rows), eligible=0, passed=0, unbound=0, failed=0,
    obligations=len(m1_rows), obligations_due_by_m3=len(m1_rows), conditional=0,
    skipped_sites=0, controls_run=2, controls_caught=2, controls_missed=0,
)
m1_base = dict(
    schema="frob.gauntlet.receipt/1", filter="ch:37", tier="G1", seed=42,
    entries=m1_entries, controls=base_ctrls, counts=dict(known_answers=m1_counts),
    gates=[dict(id=gate, line="pass", reduced=True)],
)
(cases / "m1-obligations.json").write_text(json.dumps(m1_base), encoding="utf-8")

# 2. Mixed active M1 receipt on a scratch registry with KA-828 and KA-829 seeded.
cases_active = cases / "active"
(cases_active / path).parent.mkdir(parents=True)
raw_act = raw_live
for rid in ("KA-828", "KA-829"):
    start = raw_act.index(f'id = "{rid}"')
    end = raw_act.index("\n[[ka]]", start)
    cell = raw_act[start:end].replace("nc = []", f'nc = ["test-{rid}"]')
    raw_act = raw_act[:start] + cell + raw_act[end:]
(cases_active / path).write_text(raw_act, encoding="utf-8")

act_rows = [
    r for r in tomllib.loads(raw_act)["ka"]
    if (r.get("section", "").startswith("§37.") or r.get("section", "").strip() == "§37")
    and int(r["due"][1:]) <= 1
]
ctrls = list(base_ctrls)
entries = []
for row in act_rows:
    active = bool(row["control"]["nc"])
    if active:
        ctrls.extend(dict(id=nc, gate=row["owner"], outcome="caught") for nc in row["control"]["nc"])
    for site in row["sites"]:
        entry = dict(id=f"ka:{row['id']}@{site}", site=site, outcome="obligation")
        if active and row["id"] == "KA-828" and site == "auditor":
            entry.update(outcome="unbound")
        elif active:
            entry.update(outcome="pass", measured=dict(value="refused", threshold="exact"))
        entries.append(entry)
act_counts = dict(
    due=len(act_rows), eligible=2, passed=1, unbound=1, failed=0,
    obligations=len(act_rows) - 2, obligations_due_by_m3=len(act_rows) - 2,
    conditional=0, skipped_sites=0,
    controls_run=len(ctrls), controls_caught=len(ctrls), controls_missed=0,
)
act_base = dict(
    schema="frob.gauntlet.receipt/1", filter="ch:37", tier="G1", seed=91,
    entries=entries, controls=ctrls, counts=dict(known_answers=act_counts),
    gates=[dict(id=gate, line="fail", reduced=True)],
)
for tag in ("complete", "missing", "duplicate", "missed", "wrong-total", "unmeasured", "failed"):
    case = copy.deepcopy(act_base)
    es = case["entries"]
    if tag == "missing": es.pop()
    if tag == "duplicate": es[-1] = es[0]
    if tag == "missed": case["controls"][0]["outcome"] = "missed"
    if tag == "wrong-total": case["counts"]["known_answers"]["passed"] += 1
    if tag == "unmeasured": next(e for e in es if e["outcome"] == "pass").pop("measured")
    if tag == "failed": es[0]["outcome"] = "fail"
    (cases_active / f"{tag}.json").write_text(json.dumps(case), encoding="utf-8")

# 3. M3 receipt (24 rows, overdue obligations fail GATE-GAUNT-02 -> exit 101).
m3_rows = [
    r for r in tomllib.loads(raw_live)["ka"]
    if (r.get("section", "").startswith("§37.") or r.get("section", "").strip() == "§37")
    and int(r["due"][1:]) <= 3
]
m3_entries = [
    dict(id=f"ka:{r['id']}@{s}", site=s, outcome="obligation")
    for r in m3_rows for s in r["sites"]
]
m3_counts = dict(
    due=len(m3_rows), eligible=0, passed=0, unbound=0, failed=0,
    obligations=len(m3_rows), obligations_due_by_m3=len(m3_rows), conditional=0,
    skipped_sites=0, controls_run=2, controls_caught=2, controls_missed=0,
)
m3_base = dict(
    schema="frob.gauntlet.receipt/1", filter="ch:37", tier="G1", seed=42,
    entries=m3_entries, controls=base_ctrls, counts=dict(known_answers=m3_counts),
    gates=[dict(id=gate, line="fail", reduced=True)],
)
(cases / "m3-overdue.json").write_text(json.dumps(m3_base), encoding="utf-8")
PY

_n37_tier_outcomes "${cases}" "${cases}/m1-obligations.json" 42 0 M1 >"${cases}/m1.parsed"
assert_eq "m1_safe_sites" "$(grep -c '^site_' "${cases}/m1.parsed")" "9"
assert_contains "m1_ka828_g0" "${cases}/m1.parsed" 'site_KA-828_G0_host_obligation'
assert_contains "m1_ka835_g4" "${cases}/m1.parsed" 'site_KA-835_G4_host_obligation'
assert_contains "m1_obligations_8" "${cases}/m1.parsed" $'runner_rows_obligation\t8'

_n37_tier_outcomes "${cases}/active" "${cases}/active/complete.json" 91 101 M1 >"${cases}/act.parsed"
assert_contains "mixed_row_unbound" "${cases}/act.parsed" $'runner_rows_unbound\t1'
assert_contains "auditor_site_unbound" "${cases}/act.parsed" 'site_KA-828_G0_auditor_unbound'
assert_contains "measured_site_pass" "${cases}/act.parsed" 'site_KA-829_G0_host_pass'

_n37_tier_outcomes "${cases}" "${cases}/m3-overdue.json" 42 101 M3 >"${cases}/m3.parsed"
assert_eq "m3_safe_sites" "$(grep -c '^site_' "${cases}/m3.parsed")" "29"
assert_contains "m3_obligations_24" "${cases}/m3.parsed" $'runner_rows_obligation\t24'

for tag in missing duplicate missed wrong-total unmeasured failed wrong-exit wrong-seed; do
  fixture="${tag}"
  seed=91
  code=101
  if [ "${tag}" = "wrong-exit" ]; then fixture="complete"; code=0; fi
  if [ "${tag}" = "wrong-seed" ]; then fixture="complete"; seed=92; fi
  rc=0
  _n37_tier_outcomes "${cases}/active" "${cases}/active/${fixture}.json" "${seed}" "${code}" M1 \
    >"${cases}/neg_${tag}.out" 2>&1 || rc=$?
  assert_eq "parser_rejects_${tag}" "${rc}" "1"
done

E2E_TOOL="${FROB_E2E_TOOL:-${REPO_ROOT}/target/debug/frob-e2e}"
if [[ -x "${E2E_TOOL}" ]]; then
  for lf in "${LINT_LOGS[@]}"; do
    LRC=0
    "${E2E_TOOL}" lint "${lf}" >"${SCRATCH_BASE}/lint_$(basename "${lf}").out" 2>&1 || LRC=$?
    assert_eq "frob_e2e_lint_$(basename "${lf}")" "${LRC}" "0"
  done
fi

echo "ka_safe_test.sh: ${PASS} passed, ${FAIL} failed"
[[ "${FAIL}" -eq 0 ]]
