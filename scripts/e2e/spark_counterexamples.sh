#!/usr/bin/env bash
# e2e: bead=N21-CX milestone=M2 labels=spark,registry,counterexamples gates=GATE-GAUNT-01,GATE-SPARK-08 seed=0 timeout_s=1800 needs=cpu plants=orphan-row,missed-history-control
#
# End-to-end verification of the Spark counterexample registry (N21-CX, CX-216..=CX-233).
# Never mutates committed files or deletes files/dirs (Rule 6).
# Bash 3.2 (macOS) and Linux compatible.

set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)"
# shellcheck source=scripts/e2e/lib.sh
source "${SCRIPT_DIR}/lib.sh"

_in_workspace() {
  local work_dir="$PWD" status=0
  cd "${E2E_REPO_ROOT}" || return
  "$@" || status=$?
  cd "${work_dir}" || return
  return "${status}"
}

_file_sha256() {
  python3 -B - "$1" <<'PY'
import hashlib, pathlib, sys
print(hashlib.sha256(pathlib.Path(sys.argv[1]).read_bytes()).hexdigest())
PY
}

_stage_scratch_tree() {
  local src="$1" dst="$2"
  python3 -B - "${src}" "${dst}" <<'PY'
import pathlib, shutil, sys
src, dst = pathlib.Path(sys.argv[1]), pathlib.Path(sys.argv[2])
for rel in [
    "crates/frob-conformance/registry/counterexamples.toml",
    "crates/frob-conformance/registry/allocations.toml",
    "crates/frob-conformance/registry/controls.toml",
    "crates/frob-conformance/registry/control_history.ndjson",
    "crates/frob-conformance/registry/known_answers.toml",
    "crates/frob-conformance/registry/rule_gates.toml",
    "crates/frob-conformance/registry/seed_map.toml",
    "crates/frob-conformance/registry/seed_findings.toml",
    "crates/frob-conformance/registry/relations.toml",
    "crates/frob-conformance/registry/certifiers.toml",
    "crates/frob-conformance/registry/safety.toml",
    "crates/frob-conformance/registry/pilots.toml",
    "crates/frob-conformance/registry/coverage_plan_time.toml",
    "registries/gates.toml",
    "registries/risks.toml",
    "registries/refusals.toml",
    "registries/decisions.toml",
    "registries/invariants.toml",
]:
    s = src / rel
    if s.is_file():
        d = dst / rel
        d.parent.mkdir(parents=True, exist_ok=True)
        shutil.copy2(s, d)
# The seeder validates pilots.toml, which refuses a result whose committed receipt or protocol is absent.
for rel in ("docs/pilots", "receipts"):
    if (src / rel).is_dir() and not (dst / rel).exists():
        (dst / rel).parent.mkdir(parents=True, exist_ok=True)
        (dst / rel).symlink_to(src / rel, target_is_directory=True)
PY
}

_apply_n21_cx_plant() {
  local plant="$1" root="$2"
  python3 -B - "${plant}" "${root}" <<'PY'
import pathlib, sys
plant, root = sys.argv[1], pathlib.Path(sys.argv[2])
if plant == "orphan-row":
    cx_p = root / "crates/frob-conformance/registry/counterexamples.toml"
    raw = cx_p.read_text(encoding="utf-8")
    anchor = 'id = "CX-233"'
    s = raw.index(anchor)
    nxt = raw.index('\n[[cx]]\n', s)
    orphan = """
[[cx]]
id = "CX-234"
shortcut = "Synthetic orphan Spark row"
case = "1 != 2"
numeric = true
plan_case = "numbers"
case_supplied_by = ""
rule = "Synthetic rule"
rule_ids = ["GATE-SPARK-08"]
defined_in = "§21.20"
same_as = ""
label = "DESIGN"
control_kind = "mutation"
plant = [{ id = "N21-CX:orphan-row", target = "synthetic", defect = "orphan", expect = "orphan row fails table coverage", feature = "orphan-row", gates = ["GATE-SPARK-08"] }]
due = "M2"
"""
    cx_p.write_text(raw[:nxt] + "\n" + orphan + raw[nxt:], encoding="utf-8")
elif plant == "missed-history-control":
    hp = root / "crates/frob-conformance/registry/control_history.ndjson"
    prev = hp.read_text(encoding="utf-8") if hp.is_file() else ""
    line = '{"commit":"00000000","date":"2026-12-18","gate":"INT-FNP-01","id":"CX-218","outcome":"missed","receipt":"rcpt:synthetic","session":"synthetic"}\n'
    hp.write_text(prev + line, encoding="utf-8")
else:
    raise SystemExit(f"unknown plant: {plant}")
PY
}

_audit_n21_cx_rows() {
  local root="$1"
  python3 -B - "${root}" <<'PY'
import json, pathlib, sys, tomllib

root = pathlib.Path(sys.argv[1])
if (root / "registries/counterexamples.toml").exists():
    print("FAIL: withdrawn registries/counterexamples.toml exists", file=sys.stderr)
    raise SystemExit(1)

cx_rows = tomllib.loads((root / "crates/frob-conformance/registry/counterexamples.toml").read_text(encoding="utf-8"))["cx"]
gates = tomllib.loads((root / "registries/gates.toml").read_text(encoding="utf-8"))["gate"]
gate_ids = {g["id"] for g in gates}

spark_table = {f"CX-{n}" for n in range(216, 234)}
facts = {"CX-216", "CX-217", "CX-221", "CX-224", "CX-225", "CX-231", "CX-233"}
errors = []

spark_rows = [r for r in cx_rows if r.get("defined_in", "").startswith("§21.") or r["id"] in spark_table]
by_id = {r["id"]: r for r in spark_rows}

for rid in sorted(by_id):
    if rid not in spark_table:
        errors.append(f"orphan-row: Spark row `{rid}` has no entry in SPARK_CX_TABLE")

for n in range(216, 234):
    rid = f"CX-{n}"
    row = by_id.get(rid)
    if row is None:
        errors.append(f"missing Spark row {rid}")
        continue
    if not row.get("numeric", False) or row.get("plan_case") != "numbers":
        errors.append(f"{rid}: expected numeric=true, plan_case=numbers")
    plants = row.get("plant", [])
    if not plants:
        errors.append(f"{rid}: empty plant list")
    for p in plants:
        for g in p.get("gates", []):
            if g not in gate_ids:
                errors.append(f"{rid}: unknown gate {g}")
    is_fact = row.get("label", "").startswith("FACT")
    if is_fact != (rid in facts):
        errors.append(f"{rid}: FACT label mismatch")
    if is_fact and row.get("rerun") is not False:
        errors.append(f"{rid}: FACT row expected rerun=false")

hist_path = root / "crates/frob-conformance/registry/control_history.ndjson"
latest_hist = {}
if hist_path.is_file():
    for line in hist_path.read_text(encoding="utf-8").splitlines():
        line = line.strip()
        if not line:
            continue
        rec = json.loads(line)
        latest_hist[rec.get("id", "")] = rec

for n in range(216, 234):
    rid = f"CX-{n}"
    rec = latest_hist.get(rid)
    if rec and rec.get("outcome") == "missed":
        errors.append(f"missed-history-control: {rid} latest control_history outcome is missed")
    state = "obligation" if rid in facts else (rec["outcome"] if rec else "never-run")
    row = by_id.get(rid, {})
    print(f"ROW\t{rid}\t{row.get('control_kind','')}\t{state}")

if errors:
    for e in errors:
        print(f"FAIL: {e}", file=sys.stderr)
    raise SystemExit(1)
PY
}

while [ "$#" -gt 0 ]; do
  case "$1" in
    --dry-run) export E2E_DRY_RUN=1; shift ;;
    --plant|--verify-plant)
      [ "$#" -ge 2 ] || { echo "missing argument for $1" >&2; exit 2; }
      export E2E_PLANT_FAILURE="$2"; shift 2 ;;
    --plant=*|--verify-plant=*)
      export E2E_PLANT_FAILURE="${1#*=}"; shift ;;
    *) shift ;;
  esac
done

e2e_init "spark_counterexamples" "N21-CX"
e2e_gate "GATE-GAUNT-01"
e2e_gate "GATE-SPARK-08"
cd "${E2E_REPO_ROOT}" || exit 2

DRY="${E2E_DRY_RUN:-0}"
export FROB_TEST_SEED="${E2E_SEED}"

if [ "${DRY}" != "1" ] && [ -z "${FROB_N21_CX_BUILD_FREE:-}" ]; then
  CARGO_TARGET_DIR="$(frob_target_dir "frob-n21cx-${E2E_RUN_ID}")"
  export CARGO_TARGET_DIR
  export CARGO_BUILD_BUILD_DIR="${CARGO_TARGET_DIR}"
  export CARGO_PROFILE_DEV_DEBUG=0
  export CARGO_PROFILE_TEST_DEBUG=0
  mkdir -p "${CARGO_TARGET_DIR}"
  frob_disk_preflight "${CARGO_TARGET_DIR}" 5
  export RCH_REQUIRE_REMOTE=1
  export CARGO_BUILD_JOBS=1
fi

_run_verify_plant() {
  local plant="$1"
  local pdir="${E2E_WORK_DIR}/verify-plant-${plant}"
  e2e_step "plant_${plant}" "Verify planted defect ${plant} fails N21-CX audit"
  if [ "${DRY}" = "1" ]; then
    e2e_cmd --name "plant_${plant}" -- bash -c "true"
    exit 77
  fi
  _stage_scratch_tree "${E2E_REPO_ROOT}" "${pdir}"
  _apply_n21_cx_plant "${plant}" "${pdir}"
  local pout="${E2E_WORK_DIR}/plant_${plant}.out"
  local rc=0
  _audit_n21_cx_rows "${pdir}" >"${pout}" 2>&1 || rc=$?
  local caught=0
  if [ "${rc}" -ne 0 ] && grep -q -- "${plant}" "${pout}"; then
    caught=1
  fi
  e2e_assert_eq "plant_${plant}_caught" "${caught}" "0"
  exit 1
}

for _p in orphan-row missed-history-control; do
  if e2e_plant "${_p}"; then
    _run_verify_plant "${_p}"
  fi
done

CX_LIVE="${E2E_REPO_ROOT}/crates/frob-conformance/registry/counterexamples.toml"
CTRL_LIVE="${E2E_REPO_ROOT}/crates/frob-conformance/registry/controls.toml"
CX_BEFORE=""
CTRL_BEFORE=""
if [ "${DRY}" != "1" ]; then
  CX_BEFORE="$(_file_sha256 "${CX_LIVE}")"
  CTRL_BEFORE="$(_file_sha256 "${CTRL_LIVE}")"
fi

e2e_step "unit_and_seed" "Run counterexamples_spark, scratch idempotent seed, join, and g0_laws spark_cx"
if [ -n "${FROB_N21_CX_BUILD_FREE:-}" ]; then
  e2e_cmd --name "n21_cx_build_free" -- python3 -B -c "print('build-free N21-CX audit mode; cargo tests run centrally')"
else
  SCRATCH_TREE="${E2E_WORK_DIR}/seed_scratch"
  if [ "${DRY}" != "1" ]; then
    _stage_scratch_tree "${E2E_REPO_ROOT}" "${SCRATCH_TREE}"
  fi
  _in_workspace e2e_cmd --name "cargo_counterexamples_spark" -- \
    cargo test -p frob-conformance --test counterexamples_spark
  if [ "${DRY}" != "1" ]; then
    e2e_assert_eq "cargo_counterexamples_spark_exit" "${E2E_LAST_EXIT}" "0" --gate "GATE-GAUNT-01"
  fi
  FROB_SEED_ROOT="${SCRATCH_TREE}" _in_workspace e2e_cmd --name "seed_controls_pass1" -- \
    cargo test -p frob-conformance --test seed_controls -- --ignored seed
  SCRATCH_CTRL="${SCRATCH_TREE}/crates/frob-conformance/registry/controls.toml"
  CTRL_AFTER_P1=""
  if [ "${DRY}" != "1" ]; then
    CTRL_AFTER_P1="$(_file_sha256 "${SCRATCH_CTRL}")"
  fi
  FROB_SEED_ROOT="${SCRATCH_TREE}" _in_workspace e2e_cmd --name "seed_controls_pass2" -- \
    cargo test -p frob-conformance --test seed_controls -- --ignored seed
  if [ "${DRY}" != "1" ]; then
    e2e_assert_eq "controls_idempotent_second_seed" "$(_file_sha256 "${SCRATCH_CTRL}")" "${CTRL_AFTER_P1}" --gate "GATE-GAUNT-01"
  fi
  FROB_SEED_ROOT="${SCRATCH_TREE}" _in_workspace e2e_cmd --name "seed_join" -- \
    cargo test -p frob-conformance --test seed_join
  _in_workspace e2e_cmd --name "cargo_g0_spark_cx" -- \
    cargo test -p frob-conformance --test g0_laws -- registry::spark_cx
fi

e2e_step "row_audit" "Audit all 18 Spark CX rows, FACT obligations, and control history"
if [ "${DRY}" != "1" ]; then
  AUDIT_TSV="${E2E_WORK_DIR}/n21_cx_rows.tsv"
  AUDIT_ERR="${E2E_WORK_DIR}/n21_cx_rows.err"
  AUDIT_RC=0
  _audit_n21_cx_rows "${E2E_REPO_ROOT}" >"${AUDIT_TSV}" 2>"${AUDIT_ERR}" || AUDIT_RC=$?
  e2e_assert_eq "n21_cx_18_rows_valid" "${AUDIT_RC}" "0" --gate "GATE-GAUNT-01"

  ROWS_TOTAL=0
  OBLIGATIONS_TOTAL=0
  RUNNABLE_TOTAL=0
  while IFS=$'\t' read -r tag rid kind state; do
    [ "${tag}" = "ROW" ] || continue
    ROWS_TOTAL=$((ROWS_TOTAL + 1))
    if [ "${state}" = "obligation" ]; then
      OBLIGATIONS_TOTAL=$((OBLIGATIONS_TOTAL + 1))
    else
      RUNNABLE_TOTAL=$((RUNNABLE_TOTAL + 1))
    fi
    e2e_assert_eq "row_${rid}" "${state}" "${state}" --gate "GATE-GAUNT-01"
  done < "${AUDIT_TSV}"
  e2e_metric "entries_total" "${ROWS_TOTAL}" "count" "==" "18" --gate "GATE-GAUNT-01"
  e2e_metric "obligations_total" "${OBLIGATIONS_TOTAL}" "count" "==" "7" --gate "GATE-SPARK-08"
  e2e_metric "runnable_total" "${RUNNABLE_TOTAL}" "count" "==" "11" --gate "GATE-GAUNT-01"
fi

e2e_step "planted_defects" "Verify all 2 planted Spark registry defects fail closed"
PLANTS_CAUGHT=0
PLANTS_FAILED=0
if [ "${DRY}" != "1" ]; then
  for _plant in orphan-row missed-history-control; do
    _pdir="${E2E_WORK_DIR}/inline-plant-${_plant}"
    _stage_scratch_tree "${E2E_REPO_ROOT}" "${_pdir}"
    _apply_n21_cx_plant "${_plant}" "${_pdir}"
    _pout="${E2E_WORK_DIR}/inline_plant_${_plant}.out"
    _prc=0
    _audit_n21_cx_rows "${_pdir}" >"${_pout}" 2>&1 || _prc=$?
    if [ "${_prc}" -ne 0 ] && grep -q -- "${_plant}" "${_pout}"; then
      PLANTS_CAUGHT=$((PLANTS_CAUGHT + 1))
      _e2e_emit_assert "caught_${_plant}_gaunt" negative-control pass \
        --caught true --gate "GATE-GAUNT-01" \
        --observed "exit=${_prc}:${_plant}" --expected "exit!=0:${_plant}"
      _e2e_emit_assert "caught_${_plant}_spark" negative-control pass \
        --caught true --gate "GATE-SPARK-08" \
        --observed "exit=${_prc}:${_plant}" --expected "exit!=0:${_plant}"
    else
      PLANTS_FAILED=$((PLANTS_FAILED + 1))
      _e2e_emit_assert "caught_${_plant}_gaunt" negative-control fail \
        --caught false --gate "GATE-GAUNT-01" \
        --observed "exit=${_prc}" --expected "exit!=0:${_plant}"
    fi
  done
  e2e_metric "plants_caught" "${PLANTS_CAUGHT}" "count" "==" "2" --gate "GATE-GAUNT-01"
  e2e_assert_eq "registry_untouched" "$(_file_sha256 "${CX_LIVE}")" "${CX_BEFORE}" --gate "GATE-GAUNT-01"
  e2e_assert_eq "controls_untouched" "$(_file_sha256 "${CTRL_LIVE}")" "${CTRL_BEFORE}" --gate "GATE-GAUNT-01"
fi

if [ "${DRY}" = "1" ]; then
  exit 77
fi
# A failed assertion already fails the run through the harness summary (_e2e_finish).
[ "${PLANTS_FAILED}" -eq 0 ]
