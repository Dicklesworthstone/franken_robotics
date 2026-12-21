#!/usr/bin/env bash
# e2e: bead=N20-CX milestone=M1 labels=sensorium,registry,counterexamples gates=GATE-GAUNT-02,GATE-SENS-04 seed=0 timeout_s=1800 needs=cpu plants=missing-entry,missed-history
# scripts/e2e/sensorium_controls.sh — Sensorium counterexample registry & negative-control verification (N20-CX).
#
# BEAD: N20-CX
# GATES: GATE-GAUNT-02, GATE-SENS-04
# PLANTS: missing-entry, missed-history

set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
# shellcheck source=scripts/e2e/lib.sh
source "${SCRIPT_DIR}/lib.sh"

_in_workspace() {
  local sub_rc=0
  (
    cd "${E2E_REPO_ROOT}" || exit 2
    "$@"
  ) || sub_rc=$?
  return "${sub_rc}"
}

_file_sha256() {
  shasum -a 256 "$1" | awk '{print $1}'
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

e2e_init "sensorium_controls" "N20-CX"
e2e_gate "GATE-GAUNT-02"
e2e_gate "GATE-SENS-04"
cd "${E2E_REPO_ROOT}" || exit 2

DRY="${E2E_DRY_RUN:-0}"
PLANT_MODE="${E2E_PLANT_FAILURE:-}"
CX_FILE="${E2E_REPO_ROOT}/crates/frob-conformance/registry/counterexamples.toml"
ALLOC_FILE="${E2E_REPO_ROOT}/crates/frob-conformance/registry/allocations.toml"
CONTROLS_FILE="${E2E_REPO_ROOT}/crates/frob-conformance/registry/controls.toml"
HISTORY_FILE="${E2E_REPO_ROOT}/crates/frob-conformance/registry/control_history.ndjson"

_audit_n20_cx() {
  local plant="$1"
  python3 -B - "${CX_FILE}" "${ALLOC_FILE}" "${CONTROLS_FILE}" "${HISTORY_FILE}" "${plant}" <<'PY'
import json
import pathlib
import sys
import tomllib

cx_path, alloc_path, ctrl_path, hist_path, plant = sys.argv[1:6]
cxs = tomllib.loads(pathlib.Path(cx_path).read_text("utf-8")).get("cx", [])
alloc = tomllib.loads(pathlib.Path(alloc_path).read_text("utf-8")).get("block", [])

want_ids = [f"CX-{n:03d}" for n in range(200, 216)] + [f"CX-{n:03d}" for n in range(571, 575)]
by_id = {r["id"]: r for r in cxs if r.get("id") in want_ids}
if plant == "missing-entry":
    by_id.pop("CX-204", None)

missing = [i for i in want_ids if i not in by_id]
if missing:
    print(f"FAIL missing-entry: {missing}", file=sys.stderr)
    sys.exit(1)

blk = [b for b in alloc if b.get("registry") == "cx" and b.get("owner") == "N20-CX"]
if len(blk) != 1 or blk[0].get("count") != 4 or blk[0].get("first") != 571 or blk[0].get("last") != 574:
    print(f"FAIL N20-CX allocations block mismatch: {blk}", file=sys.stderr)
    sys.exit(1)

g200 = by_id["CX-200"]["plant"][0].get("gates", [])
if "GATE-SENS-04" not in g200 or "GATE-GAUNT-03" not in g200:
    print(f"FAIL CX-200 missing Round-4 Note 1 gates: {g200}", file=sys.stderr)
    sys.exit(1)

hist_lines = pathlib.Path(hist_path).read_text("utf-8").splitlines() if pathlib.Path(hist_path).exists() else []
if plant == "missed-history":
    hist_lines.append('{"seed":"CX-200","outcome":"missed","gate":"GATE-SENS-04"}')

caught = never_run = missed = obligations = 0
for cid in want_ids:
    row = by_id[cid]
    if not row.get("numeric", True) and not row.get("case_supplied_by", ""):
        obligations += 1
    status = "never_run"
    for line in hist_lines:
        if cid in line:
            if '"outcome":"missed"' in line or '"status":"missed"' in line:
                status = "missed"
            elif '"outcome":"caught"' in line or '"status":"caught"' in line:
                status = "caught"
    if status == "missed":
        missed += 1
    elif status == "caught":
        caught += 1
    else:
        never_run += 1

print(json.dumps({
    "entries": len(by_id),
    "obligations": obligations,
    "caught": caught,
    "never_run": never_run,
    "missed": missed,
}, sort_keys=True))
if missed > 0:
    print("FAIL missed-history: Sensorium control reported missed", file=sys.stderr)
    sys.exit(1)
PY
}

# Handle standalone --plant verification mode.
if [ -n "${PLANT_MODE}" ]; then
  e2e_step "plant_${PLANT_MODE}" "Verify planted defect ${PLANT_MODE} fails N20-CX audit"
  if [ "${DRY}" = "1" ]; then
    e2e_cmd --name "plant_${PLANT_MODE}" -- bash -c "true"
    exit 77
  fi
  p_rc=0
  p_out="${E2E_WORK_DIR}/plant_${PLANT_MODE}.out"
  _audit_n20_cx "${PLANT_MODE}" >"${p_out}" 2>&1 || p_rc=$?
  caught=0
  if [ "${p_rc}" -ne 0 ] && grep -q -- "${PLANT_MODE}" "${p_out}"; then
    caught=1
  fi
  e2e_assert_eq "plant_${PLANT_MODE}_caught" "${caught}" "0"
  exit 1
fi

# Step 1: Cargo G0 registry + seeding idempotency + join commands.
# Seed a scratch copy: seeding the checkout adds the seeded control rows to its tracked registry files.
SEED_ROOT="${E2E_WORK_DIR}/seed_tree"
e2e_step "g0_and_seed" "Run g0_laws sensorium_cx, idempotent seed, and join"
if [ -n "${FROB_N20_CX_BUILD_FREE:-}" ]; then
  e2e_cmd --name "n20_cx_build_free" -- python3 -B -c "print('build-free N20-CX audit mode; cargo tests run centrally')"
else
  _in_workspace e2e_tier g0_laws "sensorium_cx"
  if [ "${DRY}" != "1" ]; then
    e2e_assert_eq "g0_sensorium_cx_exit" "${E2E_LAST_EXIT}" "0" --gate "GATE-GAUNT-02"
  fi
  if [ "${DRY}" != "1" ]; then
    e2e_stage_seed_tree "${SEED_ROOT}"
    CX_FILE="${SEED_ROOT}/crates/frob-conformance/registry/counterexamples.toml"
    ALLOC_FILE="${SEED_ROOT}/crates/frob-conformance/registry/allocations.toml"
    CONTROLS_FILE="${SEED_ROOT}/crates/frob-conformance/registry/controls.toml"
    HISTORY_FILE="${SEED_ROOT}/crates/frob-conformance/registry/control_history.ndjson"
  fi
  FROB_SEED_ROOT="${SEED_ROOT}" _in_workspace e2e_cmd --name "seed_controls_pass1" -- cargo test -p frob-conformance --test seed_controls -- --ignored seed
  digest_before=""
  if [ "${DRY}" != "1" ]; then
    digest_before="$(_file_sha256 "${CONTROLS_FILE}")"
  fi
  FROB_SEED_ROOT="${SEED_ROOT}" _in_workspace e2e_cmd --name "seed_controls_pass2" -- cargo test -p frob-conformance --test seed_controls -- --ignored seed
  if [ "${DRY}" != "1" ]; then
    digest_after="$(_file_sha256 "${CONTROLS_FILE}")"
    e2e_assert_eq "seed_idempotent_digest" "${digest_after}" "${digest_before}" --gate "GATE-GAUNT-02"
  fi
  FROB_SEED_ROOT="${SEED_ROOT}" _in_workspace e2e_cmd --name "seed_join" -- cargo test -p frob-conformance --test seed_join
fi

# Step 2: Registry integrity & per-entry Sensorium audit.
e2e_step "audit_sensorium_registry" "Audit all 20 Sensorium CX rows and control history"
if [ "${DRY}" != "1" ]; then
  audit_out_file="${E2E_WORK_DIR}/audit.json"
  audit_rc=0
  _audit_n20_cx "" >"${audit_out_file}" 2>&1 || audit_rc=$?
  e2e_assert_eq "sensorium_registry_audit_rc" "${audit_rc}" "0" --gate "GATE-GAUNT-02"
  entries_cnt="$(python3 -B -c 'import json,pathlib,sys; print(json.loads(pathlib.Path(sys.argv[1]).read_text())["entries"])' "${audit_out_file}")"
  obligations_cnt="$(python3 -B -c 'import json,pathlib,sys; print(json.loads(pathlib.Path(sys.argv[1]).read_text())["obligations"])' "${audit_out_file}")"
  missed_cnt="$(python3 -B -c 'import json,pathlib,sys; print(json.loads(pathlib.Path(sys.argv[1]).read_text())["missed"])' "${audit_out_file}")"
  e2e_assert_eq "sensorium_entries_count" "${entries_cnt}" "20" --gate "GATE-GAUNT-02"
  e2e_assert_eq "sensorium_obligations_count" "${obligations_cnt}" "1" --gate "GATE-GAUNT-02"
  e2e_assert_eq "sensorium_missed_controls" "${missed_cnt}" "0" --gate "GATE-GAUNT-02"
  e2e_metric "sensorium_entries_total" "${entries_cnt}" "count" "==" "20" --gate "GATE-GAUNT-02"
fi

# Step 3: Inline negative-control verification.
e2e_step "planted_defects" "Verify planted defects fail closed"
PLANTS_CAUGHT=0
PLANTS_FAILED=0
if [ "${DRY}" != "1" ]; then
  for _plant in missing-entry missed-history; do
    _pout="${E2E_WORK_DIR}/inline_${_plant}.out"
    _prc=0
    _audit_n20_cx "${_plant}" >"${_pout}" 2>&1 || _prc=$?
    if [ "${_prc}" -ne 0 ] && grep -q -- "${_plant}" "${_pout}"; then
      PLANTS_CAUGHT=$((PLANTS_CAUGHT + 1))
      _e2e_emit_assert "caught_${_plant}_gaunt" negative-control pass \
        --caught true --gate "GATE-GAUNT-02" \
        --observed "exit=${_prc}:${_plant}" --expected "exit!=0:${_plant}"
      _e2e_emit_assert "caught_${_plant}_sens" negative-control pass \
        --caught true --gate "GATE-SENS-04" \
        --observed "exit=${_prc}:${_plant}" --expected "exit!=0:${_plant}"
    else
      PLANTS_FAILED=$((PLANTS_FAILED + 1))
      _e2e_emit_assert "caught_${_plant}_gaunt" negative-control fail \
        --caught false --gate "GATE-GAUNT-02" \
        --observed "exit=${_prc}" --expected "exit!=0:${_plant}"
      _e2e_emit_assert "caught_${_plant}_sens" negative-control fail \
        --caught false --gate "GATE-SENS-04" \
        --observed "exit=${_prc}" --expected "exit!=0:${_plant}"
    fi
  done
  e2e_metric "controls_caught" "${PLANTS_CAUGHT}" "count" "==" "2" --gate "GATE-GAUNT-02"
fi

if [ "${DRY}" = "1" ]; then
  exit 77
fi
if [ "${PLANTS_FAILED}" -gt 0 ]; then
  exit 1
fi
exit 0
