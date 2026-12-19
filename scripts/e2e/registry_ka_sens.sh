#!/usr/bin/env bash
# e2e: bead=N20-KA milestone=M1 labels=sensorium,registry gates=GATE-GAUNT-02 seed=0 timeout_s=1800 needs=cpu plants=deleted-row,missing-test-path,to-set-at-gate
#
# End-to-end verification of the Sensorium known-answer registry (N20-KA, KA-465..=KA-524).
# Applies Round-4 review notes #1 (KA-481 tolerance set by BD-188) and #2 (KA-483 tolerance set
# by N20a-21): 60 rows, tier split G0=2 G1=48 G3=6 G4=1 G5=3, 4 open tolerances, 12 open controls,
# 2 boundary-only rows (KA-489, KA-496), 1 rerun obligation (KA-504), unreconciled pair KA-475/KA-204.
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
  mkdir -p "${dst}/crates/frob-conformance/registry" "${dst}/registries" "${dst}/docs/derivations"
  local f
  for f in \
    crates/frob-conformance/registry/allocations.toml \
    crates/frob-conformance/registry/known_answers.toml \
    crates/frob-conformance/registry/counterexamples.toml \
    crates/frob-conformance/registry/controls.toml \
    crates/frob-conformance/registry/coverage_plan_time.toml \
    registries/gates.toml \
    docs/derivations/c16-c27.md \
    docs/derivations/docking-fixture.md; do
    if [ -f "${src}/${f}" ]; then
      cp "${src}/${f}" "${dst}/${f}"
    fi
  done
  cp "${src}"/docs/derivations/sens-*.md "${dst}/docs/derivations/"
}

_apply_n20_ka_plant() {
  local plant="$1" root="$2"
  python3 -B - "${plant}" "${root}" <<'PY'
import pathlib, re, sys

plant, root = sys.argv[1], pathlib.Path(sys.argv[2])
ka_p = root / "crates/frob-conformance/registry/known_answers.toml"
raw = ka_p.read_text(encoding="utf-8")
if plant == "deleted-row":
    mut = re.sub(r'\[\[ka\]\]\nid = "KA-465".*?(?=\n\[\[ka\]\]|\Z)', "", raw, count=1, flags=re.S)
    ka_p.write_text(mut, encoding="utf-8")
elif plant == "missing-test-path":
    mut = raw.replace(
        'derivation = "docs/derivations/sens-depth-analytic.md"',
        'derivation = "docs/derivations/sens-missing-planted.md"',
        1,
    )
    ka_p.write_text(mut, encoding="utf-8")
elif plant == "to-set-at-gate":
    (root / "synthetic_gate_cite.txt").write_text("KA-466\n", encoding="utf-8")
else:
    raise SystemExit(f"unknown plant: {plant}")
PY
}

_audit_n20_ka_rows() {
  local root="$1"
  python3 -B - "${root}" <<'PY'
from fractions import Fraction
import pathlib, sys, tomllib

root = pathlib.Path(sys.argv[1])
errors = []

ka_rows = tomllib.loads((root / "crates/frob-conformance/registry/known_answers.toml").read_text(encoding="utf-8"))["ka"]
gates = {g["id"] for g in tomllib.loads((root / "registries/gates.toml").read_text(encoding="utf-8"))["gate"]}

by_id = {}
for r in ka_rows:
    rid = r.get("id", "")
    if rid:
        if rid in by_id:
            errors.append(f"duplicate-id: {rid}")
        by_id[rid] = r

expected_ids = [f"KA-{n}" for n in range(465, 525)]
tiers = {"G0": 0, "G1": 0, "G2": 0, "G3": 0, "G4": 0, "G5": 0}
open_tol = 0
open_ctrl = 0
boundary_only = 0
rerun_oblig = 0
unrec_sens = 0

for rid in expected_ids:
    row = by_id.get(rid)
    if row is None:
        errors.append(f"deleted-row: missing Sensorium row {rid}")
        continue
    t = row.get("tier", "")
    if t not in tiers:
        errors.append(f"{rid}: invalid tier {t}")
    else:
        tiers[t] += 1
    if row.get("owner") not in gates:
        errors.append(f"{rid}: unknown owner gate {row.get('owner')}")
    dp = root / row.get("derivation", "")
    if not dp.is_file():
        errors.append(f"missing-test-path: {rid} derivation `{row.get('derivation')}` missing")
    else:
        dtxt = dp.read_text(encoding="utf-8")
        if f'id = "{rid}"' not in dtxt:
            errors.append(f"{rid}: derivation `{row.get('derivation')}` omits {rid}")

    tol_kind = row.get("tolerance", {}).get("kind", "")
    ctext = row.get("control", {}).get("text", "").strip()
    is_no_ctrl = (not ctext) or ctext.lower().startswith("none stated")
    is_bnd = (not is_no_ctrl) and ("rejected" in ctext.lower() or "refuses" in ctext.lower()) and not row.get("control", {}).get("nc")

    st_parts = []
    if tol_kind == "to-set":
        open_tol += 1
        st_parts.append("obligation:tolerance")
    if is_no_ctrl:
        open_ctrl += 1
        st_parts.append("obligation:control")
    if is_bnd:
        boundary_only += 1
        st_parts.append("boundary-only")
    if row.get("label") == "FACT":
        rerun_oblig += 1
        st_parts.append("obligation:rerun")
    if row.get("printed", "").strip():
        unrec_sens += 1
        st_parts.append("flagged:unreconciled")
    st = "+".join(st_parts) if st_parts else "ready"
    print(f"ROW\t{rid}\t{t}\t{row.get('due','')}\t{st}")

if tiers != {"G0": 2, "G1": 48, "G2": 0, "G3": 6, "G4": 1, "G5": 3}:
    errors.append(f"tier-split mismatch: {tiers}")
if open_tol != 4:
    errors.append(f"open-tolerances mismatch: {open_tol} != 4")
if open_ctrl != 12:
    errors.append(f"open-controls mismatch: {open_ctrl} != 12")
if boundary_only != 2:
    errors.append(f"boundary-only mismatch: {boundary_only} != 2")
if rerun_oblig != 1:
    errors.append(f"rerun-oblig mismatch: {rerun_oblig} != 1")
if unrec_sens != 1:
    errors.append(f"unreconciled-sens mismatch: {unrec_sens} != 1")
ka204 = by_id.get("KA-204")
if not (ka204 and ka204.get("printed", "").strip()):
    errors.append("KA-204 must be flagged unreconciled alongside KA-475")

cite_p = root / "synthetic_gate_cite.txt"
if cite_p.is_file():
    cited = cite_p.read_text(encoding="utf-8").strip()
    crow = by_id.get(cited)
    if crow and crow.get("tolerance", {}).get("kind") == "to-set":
        errors.append(f"to-set-at-gate: gate record cites {cited} while tolerance is to-set")

# Exact rational hand checks (KA-468, KA-473, KA-475, KA-486, KA-491, KA-501, KA-503)
assert Fraction(25, 1) * Fraction(1, 10) == Fraction(5, 2)
assert Fraction(20, 1) * Fraction(50, 1_000_000) == Fraction(1, 1000)
assert Fraction(1, 5) / Fraction(1, 100) == Fraction(20, 1)
assert sum(1 for i in range(17) for j in range(33) if 2 * j < 32 + i) == 344
assert Fraction(1, 1) - Fraction(64, 65) == Fraction(1, 65)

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

e2e_init "registry_ka_sens" "N20-KA"
e2e_gate "GATE-GAUNT-02"
cd "${E2E_REPO_ROOT}" || exit 2

DRY="${E2E_DRY_RUN:-0}"
export FROB_TEST_SEED="${E2E_SEED}"

if [ "${DRY}" != "1" ] && [ -z "${FROB_N20_KA_BUILD_FREE:-}" ]; then
  CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$(frob_target_dir "frob-n20ka-${E2E_RUN_ID}")}"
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
  e2e_step "plant_${plant}" "Verify planted defect ${plant} fails N20-KA audit"
  if [ "${DRY}" = "1" ]; then
    e2e_cmd --name "plant_${plant}" -- bash -c "true"
    exit 77
  fi
  _stage_scratch_tree "${E2E_REPO_ROOT}" "${pdir}"
  _apply_n20_ka_plant "${plant}" "${pdir}"
  local pout="${E2E_WORK_DIR}/plant_${plant}.out"
  local rc=0
  _audit_n20_ka_rows "${pdir}" >"${pout}" 2>&1 || rc=$?
  local caught=0
  if [ "${rc}" -ne 0 ] && grep -q -- "${plant}" "${pout}"; then
    caught=1
  fi
  e2e_assert_eq "plant_${plant}_caught" "${caught}" "0"
  if [ "${caught}" -eq 1 ]; then
    exit 1
  fi
  exit 0
}

for _p in deleted-row missing-test-path to-set-at-gate; do
  if e2e_plant "${_p}"; then
    _run_verify_plant "${_p}"
  fi
done

KA_LIVE="${E2E_REPO_ROOT}/crates/frob-conformance/registry/known_answers.toml"
KA_BEFORE=""
if [ "${DRY}" != "1" ]; then
  KA_BEFORE="$(_file_sha256 "${KA_LIVE}")"
fi

e2e_step "unit_and_registry" "Run registry_ka_sens and registry_check"
if [ -n "${FROB_N20_KA_BUILD_FREE:-}" ]; then
  e2e_cmd --name "n20_ka_build_free" -- python3 -B -c "print('build-free N20-KA audit mode; cargo tests run centrally')"
else
  _in_workspace e2e_cmd --name "cargo_registry_ka_sens" -- cargo test -p frob-conformance --test registry_ka_sens
  if [ "${DRY}" != "1" ]; then
    e2e_assert_eq "cargo_registry_ka_sens_exit" "${E2E_LAST_EXIT}" "0" --gate "GATE-GAUNT-02"
  fi
  _in_workspace e2e_cmd --name "cargo_registry_check" -- cargo test -p frob-conformance --test registry_check
  if [ "${DRY}" != "1" ]; then
    e2e_assert_eq "cargo_registry_check_exit" "${E2E_LAST_EXIT}" "0" --gate "GATE-GAUNT-02"
  fi
fi

e2e_step "row_audit" "Audit all 60 Sensorium KA rows (KA-465..=524), tier split, open obligations, and flags"
if [ "${DRY}" != "1" ]; then
  AUDIT_TSV="${E2E_WORK_DIR}/n20_ka_rows.tsv"
  AUDIT_ERR="${E2E_WORK_DIR}/n20_ka_rows.err"
  AUDIT_RC=0
  _audit_n20_ka_rows "${E2E_REPO_ROOT}" >"${AUDIT_TSV}" 2>"${AUDIT_ERR}" || AUDIT_RC=$?
  e2e_assert_eq "n20_ka_60_rows_valid" "${AUDIT_RC}" "0" --gate "GATE-GAUNT-02"

  ROWS_TOTAL=0
  OPEN_TOL=0
  OPEN_CTRL=0
  while IFS=$'\t' read -r tag rid tier due st; do
    [ "${tag}" = "ROW" ] || continue
    ROWS_TOTAL=$((ROWS_TOTAL + 1))
    case "${st}" in
      *obligation:tolerance*) OPEN_TOL=$((OPEN_TOL + 1)) ;;
    esac
    case "${st}" in
      *obligation:control*) OPEN_CTRL=$((OPEN_CTRL + 1)) ;;
    esac
    tier_ok=0
    case "${tier}" in
      G0|G1|G2|G3|G4|G5) tier_ok=1 ;;
    esac
    e2e_assert_eq "row_${rid}" "${tier_ok}:${due}" "1:M3" --gate "GATE-GAUNT-02"
  done < "${AUDIT_TSV}"
  e2e_metric "entries_total" "${ROWS_TOTAL}" "count" "==" "60" --gate "GATE-GAUNT-02"
  e2e_metric "open_tolerances" "${OPEN_TOL}" "count" "==" "4" --gate "GATE-GAUNT-02"
  e2e_metric "open_controls" "${OPEN_CTRL}" "count" "==" "12" --gate "GATE-GAUNT-02"
fi

e2e_step "planted_defects" "Verify all 3 planted Sensorium KA defects fail closed on scratch"
PLANTS_CAUGHT=0
PLANTS_FAILED=0
if [ "${DRY}" != "1" ]; then
  for _plant in deleted-row missing-test-path to-set-at-gate; do
    _pdir="${E2E_WORK_DIR}/inline-plant-${_plant}"
    _stage_scratch_tree "${E2E_REPO_ROOT}" "${_pdir}"
    _apply_n20_ka_plant "${_plant}" "${_pdir}"
    _pout="${E2E_WORK_DIR}/inline_plant_${_plant}.out"
    _prc=0
    _audit_n20_ka_rows "${_pdir}" >"${_pout}" 2>&1 || _prc=$?
    if [ "${_prc}" -ne 0 ] && grep -q -- "${_plant}" "${_pout}"; then
      PLANTS_CAUGHT=$((PLANTS_CAUGHT + 1))
      _e2e_emit_assert "caught_${_plant}_gaunt" negative-control pass \
        --caught true --gate "GATE-GAUNT-02" \
        --observed "exit=${_prc}:${_plant}" --expected "exit!=0:${_plant}"
    else
      PLANTS_FAILED=$((PLANTS_FAILED + 1))
      _e2e_emit_assert "caught_${_plant}_gaunt" negative-control fail \
        --caught false --gate "GATE-GAUNT-02" \
        --observed "exit=${_prc}" --expected "exit!=0:${_plant}"
    fi
  done
  e2e_metric "plants_caught" "${PLANTS_CAUGHT}" "count" "==" "3" --gate "GATE-GAUNT-02"
  e2e_assert_eq "registry_untouched" "$(_file_sha256 "${KA_LIVE}")" "${KA_BEFORE}" --gate "GATE-GAUNT-02"
fi

if [ "${DRY}" = "1" ]; then
  exit 77
fi
# A failed assertion already fails the run through the harness summary (_e2e_finish).
[ "${PLANTS_FAILED}" -eq 0 ]
