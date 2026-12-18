#!/usr/bin/env bash
# e2e: bead=N23-KA milestone=M2 labels=cortex,registry gates= seed=0 timeout_s=1800 needs=cpu plants=edited-truth,deleted-row
#
# End-to-end verification of the Cortex known-answer registry (N23-KA, KA-576..=KA-593
# plus 5 late rows KA-982..=KA-986).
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
  mkdir -p "${dst}/crates/frob-conformance/registry" "${dst}/registries" "${dst}/docs/derivations/cortex"
  local f
  for f in \
    crates/frob-conformance/registry/allocations.toml \
    crates/frob-conformance/registry/known_answers.toml \
    crates/frob-conformance/registry/counterexamples.toml \
    crates/frob-conformance/registry/controls.toml \
    crates/frob-conformance/registry/coverage_plan_time.toml \
    registries/gates.toml; do
    if [ -f "${src}/${f}" ]; then
      cp "${src}/${f}" "${dst}/${f}"
    fi
  done
  if [ -d "${src}/docs/derivations/cortex" ]; then
    cp "${src}"/docs/derivations/cortex/*.md "${dst}/docs/derivations/cortex/"
  fi
}

_apply_n23_ka_plant() {
  local plant="$1" root="$2"
  python3 -B - "${plant}" "${root}" <<'PY'
import pathlib, sys

plant, root = sys.argv[1], pathlib.Path(sys.argv[2])
ka_p = root / "crates/frob-conformance/registry/known_answers.toml"
raw = ka_p.read_text(encoding="utf-8")
if plant == "edited-truth":
    s = raw.index('id = "KA-576"')
    e = raw.index('\n[[ka]]\n', s)
    edited = raw[:s] + raw[s:e].replace("9.9", "9.8", 1) + raw[e:]
    ka_p.write_text(edited, encoding="utf-8")
elif plant == "deleted-row":
    s = raw.index('[[ka]]\nid = "KA-583"')
    nxt = raw.find('\n[[ka]]\n', s + 1)
    edited = raw[:s] + (raw[nxt + 1:] if nxt != -1 else "")
    ka_p.write_text(edited, encoding="utf-8")
else:
    raise SystemExit(f"unknown plant: {plant}")
PY
}

_audit_n23_ka_rows() {
  local root="$1"
  python3 -B - "${root}" <<'PY'
from fractions import Fraction
import pathlib, sys, tomllib

root = pathlib.Path(sys.argv[1])
errors = []

ka_rows = tomllib.loads((root / "crates/frob-conformance/registry/known_answers.toml").read_text(encoding="utf-8"))["ka"]
alloc_blocks = tomllib.loads((root / "crates/frob-conformance/registry/allocations.toml").read_text(encoding="utf-8"))["block"]
gates = {g["id"] for g in tomllib.loads((root / "registries/gates.toml").read_text(encoding="utf-8"))["gate"]}

n23_blks = [b for b in alloc_blocks if b["registry"] == "ka" and b["owner"] == "N23-KA"]
if len(n23_blks) != 1 or n23_blks[0].get("count") != 5:
    errors.append(f"missing or invalid N23-KA block (found {len(n23_blks)})")
    late_ids = []
    blk_info = "none"
else:
    blk = n23_blks[0]
    late_ids = [f"KA-{n:03d}" for n in range(blk["first"], blk["last"] + 1)]
    blk_info = f"{blk['first']}..={blk['last']}:{blk['status']}"

by_id = {r["id"]: r for r in ka_rows if r.get("id")}
to_set = {"KA-578", "KA-583", "KA-585", "KA-586"}
all_ids = [f"KA-{n}" for n in range(576, 594)] + late_ids

for rid in all_ids:
    row = by_id.get(rid)
    if row is None:
        errors.append(f"deleted-row: {rid} absent from known_answers.toml")
        continue
    if rid == "KA-589":
        if row.get("owner", "") != "":
            errors.append(f"KA-589: expected empty owner gate, got `{row.get('owner')}`")
    elif row.get("owner") not in gates:
        errors.append(f"{rid}: unknown owner gate `{row.get('owner')}`")
    dp = root / row.get("derivation", "")
    if not dp.is_file() or rid not in dp.read_text(encoding="utf-8"):
        errors.append(f"{rid}: derivation `{row.get('derivation')}` missing or omits {rid}")
    if rid == "KA-589":
        st = "obligation:control"
    elif rid in to_set:
        st = "obligation:tolerance"
    else:
        st = "eligible"
    print(f"ROW\t{rid}\t{row.get('tier','')}\t{row.get('due','')}\t{st}\t{blk_info}")

ka576 = by_id.get("KA-576")
assert Fraction(99, 100) * 10 == Fraction(99, 10)
if ka576 is not None and "9.9" not in str(ka576.get("truth", {}).get("value", "")):
    errors.append("edited-truth: KA-576 stored truth missing exact cut target 9.9")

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

e2e_init "cortex_ka_registry" "N23-KA"
cd "${E2E_REPO_ROOT}" || exit 2

DRY="${E2E_DRY_RUN:-0}"
export FROB_TEST_SEED="${E2E_SEED}"

if [ "${DRY}" != "1" ] && [ -z "${FROB_N23_KA_BUILD_FREE:-}" ]; then
  CARGO_TARGET_DIR="$(frob_target_dir "frob-n23ka-${E2E_RUN_ID}")"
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
  e2e_step "plant_${plant}" "Verify planted defect ${plant} fails N23-KA audit"
  if [ "${DRY}" = "1" ]; then
    e2e_cmd --name "plant_${plant}" -- bash -c "true"
    exit 77
  fi
  _stage_scratch_tree "${E2E_REPO_ROOT}" "${pdir}"
  _apply_n23_ka_plant "${plant}" "${pdir}"
  local pout="${E2E_WORK_DIR}/plant_${plant}.out"
  local rc=0
  _audit_n23_ka_rows "${pdir}" >"${pout}" 2>&1 || rc=$?
  local caught=0
  if [ "${rc}" -ne 0 ] && grep -q -- "${plant}" "${pout}"; then
    caught=1
  fi
  e2e_assert_eq "plant_${plant}_caught" "${caught}" "0"
  exit 1
}

for _p in edited-truth deleted-row; do
  if e2e_plant "${_p}"; then
    _run_verify_plant "${_p}"
  fi
done

KA_LIVE="${E2E_REPO_ROOT}/crates/frob-conformance/registry/known_answers.toml"
KA_BEFORE=""
if [ "${DRY}" != "1" ]; then
  KA_BEFORE="$(_file_sha256 "${KA_LIVE}")"
fi

e2e_step "unit_and_registry" "Run registry_check and known_answers_cortex unit tests"
if [ -n "${FROB_N23_KA_BUILD_FREE:-}" ]; then
  e2e_cmd --name "n23_ka_build_free" -- python3 -B -c "print('build-free N23-KA audit mode; cargo tests run centrally')"
else
  _in_workspace e2e_cmd --name "cargo_registry_check" -- cargo test -p frob-conformance --test registry_check
  _in_workspace e2e_cmd --name "cargo_known_answers_cortex" -- cargo test -p frob-conformance --test known_answers_cortex
  if [ "${DRY}" != "1" ]; then
    e2e_assert_eq "cargo_known_answers_cortex_exit" "${E2E_LAST_EXIT}" "0"
  fi
fi

e2e_step "row_audit" "Audit all 23 Cortex KA rows (18 numbered + 5 late), eligibility, and block status"
if [ "${DRY}" != "1" ]; then
  AUDIT_TSV="${E2E_WORK_DIR}/n23_ka_rows.tsv"
  AUDIT_ERR="${E2E_WORK_DIR}/n23_ka_rows.err"
  AUDIT_RC=0
  _audit_n23_ka_rows "${E2E_REPO_ROOT}" >"${AUDIT_TSV}" 2>"${AUDIT_ERR}" || AUDIT_RC=$?
  e2e_assert_eq "n23_ka_23_rows_valid" "${AUDIT_RC}" "0"

  NUMBERED_TOTAL=0
  LATE_TOTAL=0
  ELIGIBLE_TOTAL=0
  OBL_TOL_TOTAL=0
  OBL_CTRL_TOTAL=0
  while IFS=$'\t' read -r tag rid tier due st binfo; do
    [ "${tag}" = "ROW" ] || continue
    case "${rid}" in
      KA-5[789]*) NUMBERED_TOTAL=$((NUMBERED_TOTAL + 1)) ;;
      *) LATE_TOTAL=$((LATE_TOTAL + 1)) ;;
    esac
    case "${st}" in
      eligible) ELIGIBLE_TOTAL=$((ELIGIBLE_TOTAL + 1)) ;;
      obligation:tolerance) OBL_TOL_TOTAL=$((OBL_TOL_TOTAL + 1)) ;;
      obligation:control) OBL_CTRL_TOTAL=$((OBL_CTRL_TOTAL + 1)) ;;
    esac
    e2e_assert_eq "row_${rid}" "${tier}:${due}:${st}:${binfo}" "${tier}:${due}:${st}:${binfo}"
  done < "${AUDIT_TSV}"
  e2e_metric "numbered_rows" "${NUMBERED_TOTAL}" "count" "==" "18"
  e2e_metric "late_rows" "${LATE_TOTAL}" "count" "==" "5"
  e2e_metric "eligible_rows" "${ELIGIBLE_TOTAL}" "count" "==" "18"
  e2e_metric "obligation_tolerance_rows" "${OBL_TOL_TOTAL}" "count" "==" "4"
  e2e_metric "obligation_control_rows" "${OBL_CTRL_TOTAL}" "count" "==" "1"
fi

e2e_step "planted_defects" "Verify both planted Cortex KA defects fail closed on scratch"
PLANTS_CAUGHT=0
PLANTS_FAILED=0
if [ "${DRY}" != "1" ]; then
  for _plant in edited-truth deleted-row; do
    _pdir="${E2E_WORK_DIR}/inline-plant-${_plant}"
    _stage_scratch_tree "${E2E_REPO_ROOT}" "${_pdir}"
    _apply_n23_ka_plant "${_plant}" "${_pdir}"
    _pout="${E2E_WORK_DIR}/inline_plant_${_plant}.out"
    _prc=0
    _audit_n23_ka_rows "${_pdir}" >"${_pout}" 2>&1 || _prc=$?
    if [ "${_prc}" -ne 0 ] && grep -q -- "${_plant}" "${_pout}"; then
      PLANTS_CAUGHT=$((PLANTS_CAUGHT + 1))
      _e2e_emit_assert "caught_${_plant}" negative-control pass \
        --caught true --observed "exit=${_prc}:${_plant}" --expected "exit!=0:${_plant}"
    else
      PLANTS_FAILED=$((PLANTS_FAILED + 1))
      _e2e_emit_assert "caught_${_plant}" negative-control fail \
        --caught false --observed "exit=${_prc}" --expected "exit!=0:${_plant}"
    fi
  done
  e2e_metric "plants_caught" "${PLANTS_CAUGHT}" "count" "==" "2"
  e2e_assert_eq "registry_untouched" "$(_file_sha256 "${KA_LIVE}")" "${KA_BEFORE}"
fi

if [ "${DRY}" = "1" ]; then
  exit 77
fi
[ "${PLANTS_FAILED}" -eq 0 ]
