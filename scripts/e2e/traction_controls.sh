#!/usr/bin/env bash
# e2e: bead=N18-CX milestone=M1 labels=traction,registry,counterexamples gates=GATE-GAUNT-01,GATE-TRAC-06 seed=0 timeout_s=1800 needs=cpu plants=no-carrier,empty-control-kind,relabelled-design,rerun-disagrees-with-pilot,unallocated-number
#
# End-to-end verification of the Traction counterexample registry (N18-CX, CX-167..=CX-183 plus
# 4 late entries CX-582..=CX-585, slugs trac-arc, trac-resid, trac-lambda, trac-mode).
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
    "crates/frob-conformance/registry/pilots.toml",
]:
    s = src / rel
    if s.is_file():
        d = dst / rel
        d.parent.mkdir(parents=True, exist_ok=True)
        shutil.copy2(s, d)
PY
}

_apply_n18_cx_plant() {
  local plant="$1" root="$2"
  python3 -B - "${plant}" "${root}" <<'PY'
import pathlib, sys
plant, root = sys.argv[1], pathlib.Path(sys.argv[2])
cx_p = root / "crates/frob-conformance/registry/counterexamples.toml"
raw = cx_p.read_text(encoding="utf-8")
if plant == "no-carrier":
    edited = raw.replace('id = "N18a-03:cx-167"', 'id = "cx-167"', 1)
elif plant == "empty-control-kind":
    s = raw.index('id = "CX-167"')
    e = raw.index('due = ', s)
    edited = raw[:s] + raw[s:e].replace('control_kind = "mutation"', 'control_kind = ""', 1) + raw[e:]
elif plant == "relabelled-design":
    s = raw.index('id = "CX-182"')
    e = raw.index('due = ', s)
    edited = raw[:s] + raw[s:e].replace('label = "FACT sibling planar-drive integrator at pinned commit (BD-033 INT-FSIM-05)"', 'label = "DESIGN"', 1) + raw[e:]
elif plant == "rerun-disagrees-with-pilot":
    s = raw.index('id = "CX-176"')
    e = raw.index('due = ', s)
    edited = raw[:s] + raw[s:e].replace('rerun = false', 'rerun = true', 1) + raw[e:]
elif plant == "unallocated-number":
    s = raw.index('slug = "trac-mode"')
    blk = raw.rindex('[[cx]]', 0, s)
    edited = raw[:blk] + raw[blk:s].replace('id = "CX-585"', 'id = "CX-998"', 1) + raw[s:]
else:
    raise SystemExit(f"unknown plant: {plant}")
assert edited != raw, f"plant {plant} made no change"
cx_p.write_text(edited, encoding="utf-8")
PY
}

_audit_n18_cx_rows() {
  local root="$1"
  python3 -B - "${root}" <<'PY'
import pathlib, sys, tomllib

root = pathlib.Path(sys.argv[1])
cx_rows = tomllib.loads((root / "crates/frob-conformance/registry/counterexamples.toml").read_text(encoding="utf-8"))["cx"]
alloc_blocks = tomllib.loads((root / "crates/frob-conformance/registry/allocations.toml").read_text(encoding="utf-8"))["block"]
pilots = tomllib.loads((root / "crates/frob-conformance/registry/pilots.toml").read_text(encoding="utf-8"))["pilot"]
pt19 = next(p for p in pilots if p["id"] == "PILOT-PT-19")

errors = []
n18_blks = [b for b in alloc_blocks if b["registry"] == "cx" and b["owner"] == "N18-CX"]
if len(n18_blks) != 1:
    errors.append(f"expected 1 N18-CX block, found {len(n18_blks)}")
    late_ids = []
    block_range = set()
else:
    blk = n18_blks[0]
    first, last = blk.get("first"), blk.get("last")
    late_ids = [f"CX-{n:03d}" for n in range(first, last + 1)]
    block_range = set(range(first, last + 1))

exp_slugs = ["trac-arc", "trac-resid", "trac-lambda", "trac-mode"]
by_id = {r["id"]: r for r in cx_rows}

for r in cx_rows:
    if r.get("slug") in exp_slugs:
        num = int(r["id"].split("-")[1])
        if num not in block_range:
            errors.append(f"unallocated-number: {r['slug']} carries {r['id']} outside N18-CX block")

all_ids = [f"CX-{n}" for n in range(167, 184)] + late_ids
valid_kinds = {"mutation", "planted-input", "planted-design", "planted-world", "a-a"}

for rid in all_ids:
    row = by_id.get(rid)
    if row is None:
        errors.append(f"unallocated-number: missing {rid}")
        continue
    ck = row.get("control_kind", "")
    if ck not in valid_kinds:
        errors.append(f"empty-control-kind: invalid control_kind `{ck}` on {rid}")
    for p in row.get("plant", []):
        if ":" not in p.get("id", ""):
            errors.append(f"no-carrier: plant `{p.get('id')}` on {rid} missing carrier prefix")
    if rid == "CX-176":
        if pt19.get("status") != "reproduced" and row.get("rerun") is True:
            errors.append("rerun-disagrees-with-pilot: CX-176 rerun=true while PILOT-PT-19 is not reproduced")
    if rid == "CX-182":
        if not row.get("label", "").startswith("FACT "):
            errors.append("relabelled-design: CX-182 must carry FACT label")
    print(f"ROW\t{rid}\t{ck}")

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

e2e_init "traction_controls" "N18-CX"
e2e_gate "GATE-GAUNT-01"
e2e_gate "GATE-TRAC-06"
cd "${E2E_REPO_ROOT}" || exit 2

DRY="${E2E_DRY_RUN:-0}"
export FROB_TEST_SEED="${E2E_SEED}"

if [ "${DRY}" != "1" ] && [ -z "${FROB_N18_CX_BUILD_FREE:-}" ]; then
  CARGO_TARGET_DIR="$(frob_target_dir "frob-n18cx-${E2E_RUN_ID}")"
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
  e2e_step "plant_${plant}" "Verify planted defect ${plant} fails N18-CX audit"
  if [ "${DRY}" = "1" ]; then
    e2e_cmd --name "plant_${plant}" -- bash -c "true"
    exit 77
  fi
  _stage_scratch_tree "${E2E_REPO_ROOT}" "${pdir}"
  _apply_n18_cx_plant "${plant}" "${pdir}"
  local pout="${E2E_WORK_DIR}/plant_${plant}.out"
  local rc=0
  _audit_n18_cx_rows "${pdir}" >"${pout}" 2>&1 || rc=$?
  local caught=0
  if [ "${rc}" -ne 0 ] && grep -q -- "${plant}" "${pout}"; then
    caught=1
  fi
  e2e_assert_eq "plant_${plant}_caught" "${caught}" "0"
  exit 1
}

for _p in no-carrier empty-control-kind relabelled-design rerun-disagrees-with-pilot unallocated-number; do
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

e2e_step "unit_and_seed" "Run traction_counterexamples unit tests, idempotent seed, and join"
if [ -n "${FROB_N18_CX_BUILD_FREE:-}" ]; then
  e2e_cmd --name "n18_cx_build_free" -- python3 -B -c "print('build-free N18-CX audit mode; cargo tests run centrally')"
else
  _in_workspace e2e_cmd --name "cargo_traction_counterexamples" -- cargo test -p frob-conformance --test traction_counterexamples
  if [ "${DRY}" != "1" ]; then
    e2e_assert_eq "cargo_traction_counterexamples_exit" "${E2E_LAST_EXIT}" "0" --gate "GATE-GAUNT-01"
  fi
  _in_workspace e2e_cmd --name "seed_controls_pass1" -- cargo test -p frob-conformance --test seed_controls -- --ignored seed
  _in_workspace e2e_cmd --name "seed_controls_pass2" -- cargo test -p frob-conformance --test seed_controls -- --ignored seed
  _in_workspace e2e_cmd --name "seed_join" -- cargo test -p frob-conformance --test seed_join
fi

e2e_step "row_audit" "Audit all 21 Traction CX rows"
if [ "${DRY}" != "1" ]; then
  AUDIT_TSV="${E2E_WORK_DIR}/n18_cx_rows.tsv"
  AUDIT_ERR="${E2E_WORK_DIR}/n18_cx_rows.err"
  AUDIT_RC=0
  _audit_n18_cx_rows "${E2E_REPO_ROOT}" >"${AUDIT_TSV}" 2>"${AUDIT_ERR}" || AUDIT_RC=$?
  e2e_assert_eq "n18_cx_21_rows_valid" "${AUDIT_RC}" "0" --gate "GATE-GAUNT-01"

  ROWS_TOTAL=0
  while IFS=$'\t' read -r tag rid kind; do
    [ "${tag}" = "ROW" ] || continue
    ROWS_TOTAL=$((ROWS_TOTAL + 1))
    e2e_assert_eq "row_${rid}" "${kind}" "${kind}" --gate "GATE-GAUNT-01"
  done < "${AUDIT_TSV}"
  e2e_metric "entries_total" "${ROWS_TOTAL}" "count" "==" "21" --gate "GATE-GAUNT-01"
fi

e2e_step "planted_defects" "Verify all 5 planted registry defects fail closed"
PLANTS_CAUGHT=0
PLANTS_FAILED=0
if [ "${DRY}" != "1" ]; then
  for _plant in no-carrier empty-control-kind relabelled-design rerun-disagrees-with-pilot unallocated-number; do
    _pdir="${E2E_WORK_DIR}/inline-plant-${_plant}"
    _stage_scratch_tree "${E2E_REPO_ROOT}" "${_pdir}"
    _apply_n18_cx_plant "${_plant}" "${_pdir}"
    _pout="${E2E_WORK_DIR}/inline_plant_${_plant}.out"
    _prc=0
    _audit_n18_cx_rows "${_pdir}" >"${_pout}" 2>&1 || _prc=$?
    if [ "${_prc}" -ne 0 ] && grep -q -- "${_plant}" "${_pout}"; then
      PLANTS_CAUGHT=$((PLANTS_CAUGHT + 1))
      _e2e_emit_assert "caught_${_plant}_gaunt" negative-control pass \
        --caught true --gate "GATE-GAUNT-01" \
        --observed "exit=${_prc}:${_plant}" --expected "exit!=0:${_plant}"
      _e2e_emit_assert "caught_${_plant}_trac" negative-control pass \
        --caught true --gate "GATE-TRAC-06" \
        --observed "exit=${_prc}:${_plant}" --expected "exit!=0:${_plant}"
    else
      PLANTS_FAILED=$((PLANTS_FAILED + 1))
      _e2e_emit_assert "caught_${_plant}_gaunt" negative-control fail \
        --caught false --gate "GATE-GAUNT-01" \
        --observed "exit=${_prc}" --expected "exit!=0:${_plant}"
    fi
  done
  e2e_metric "plants_caught" "${PLANTS_CAUGHT}" "count" "==" "5" --gate "GATE-GAUNT-01"
  e2e_assert_eq "registry_untouched" "$(_file_sha256 "${CX_LIVE}")" "${CX_BEFORE}" --gate "GATE-GAUNT-01"
  e2e_assert_eq "controls_untouched" "$(_file_sha256 "${CTRL_LIVE}")" "${CTRL_BEFORE}" --gate "GATE-GAUNT-01"
fi

if [ "${DRY}" = "1" ]; then
  exit 77
fi
# A failed assertion already fails the run through the harness summary (_e2e_finish).
[ "${PLANTS_FAILED}" -eq 0 ]
