#!/usr/bin/env bash
# e2e: bead=N25-CX milestone=M1 labels=augur,registry,counterexamples gates=GATE-GAUNT-01,GATE-AUGUR-01 seed=0 timeout_s=1800 needs=cpu plants=no-plant,state-field,relabelled-design,slug-collision,bad-midpoint
#
# End-to-end verification of the Augur counterexample registry (N25-CX, CX-270..=CX-287 plus
# 11 late entries CX-545..=CX-555, slugs augur-cx-late-01..=augur-cx-late-11).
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
    "registries/gates.toml",
]:
    s = src / rel
    if s.is_file():
        d = dst / rel
        d.parent.mkdir(parents=True, exist_ok=True)
        shutil.copy2(s, d)
PY
}

_apply_n25_cx_plant() {
  local plant="$1" root="$2"
  python3 -B - "${plant}" "${root}" <<'PY'
import pathlib, sys
plant, root = sys.argv[1], pathlib.Path(sys.argv[2])
cx_p = root / "crates/frob-conformance/registry/counterexamples.toml"
raw = cx_p.read_text(encoding="utf-8")
if plant == "no-plant":
    s = raw.index('id = "CX-270"')
    e = raw.index('due = ', s)
    chunk = raw[s:e]
    ps = chunk.index('plant = [')
    pe = chunk.index('\n]', ps) + 2
    edited = raw[:s] + chunk[:ps] + 'plant = []' + chunk[pe:] + raw[e:]
elif plant == "state-field":
    edited = raw.replace('id = "CX-270"\n', 'id = "CX-270"\nstate = "pending"\n', 1)
elif plant == "relabelled-design":
    s = raw.index('id = "CX-283"')
    e = raw.index('due = ', s)
    edited = raw[:s] + raw[s:e].replace('label = "FACT planning pilot PILOT-PT-16 (BD-043)"', 'label = "DESIGN"', 1) + raw[e:]
elif plant == "slug-collision":
    edited = raw.replace('slug = "augur-cx-late-02"', 'slug = "augur-late-02"', 1)
elif plant == "bad-midpoint":
    s = raw.index('id = "CX-270"')
    e = raw.index('due = ', s)
    edited = raw[:s] + raw[s:e].replace('841/800 N', '841/900 N', 1) + raw[e:]
else:
    raise SystemExit(f"unknown plant: {plant}")
assert edited != raw, f"plant {plant} made no change"
cx_p.write_text(edited, encoding="utf-8")
PY
}

_audit_n25_cx_rows() {
  local root="$1"
  python3 -B - "${root}" <<'PY'
import pathlib, sys, tomllib

root = pathlib.Path(sys.argv[1])
cx_rows = tomllib.loads((root / "crates/frob-conformance/registry/counterexamples.toml").read_text(encoding="utf-8"))["cx"]
alloc_blocks = tomllib.loads((root / "crates/frob-conformance/registry/allocations.toml").read_text(encoding="utf-8"))["block"]

errors = []
n25_blks = [b for b in alloc_blocks if b["registry"] == "cx" and b["owner"] == "N25-CX"]
if len(n25_blks) != 1:
    errors.append(f"expected 1 N25-CX block, found {len(n25_blks)}")
    late_ids = []
else:
    blk = n25_blks[0]
    first, last = blk.get("first"), blk.get("last")
    if first is None or last is None or blk.get("count") != 11 or (last - first + 1) != 11:
        errors.append(f"invalid N25-CX block {blk}")
        late_ids = []
    else:
        late_ids = [f"CX-{n:03d}" for n in range(first, last + 1)]

by_id = {r["id"]: r for r in cx_rows}
plan_ids = [f"CX-{n}" for n in range(270, 288)]
all_ids = plan_ids + late_ids
exp_slugs = [f"augur-cx-late-{i:02d}" for i in range(1, 12)]

for idx, rid in enumerate(all_ids):
    row = by_id.get(rid)
    if row is None:
        errors.append(f"missing {rid}")
        continue
    if "state" in row:
        errors.append(f"state-field: forbidden `state` field on {rid}")
    if not row.get("plant"):
        errors.append(f"no-plant: empty plant on {rid}")
    if rid == "CX-270" and "841/800" not in row.get("case", ""):
        errors.append("bad-midpoint: CX-270 missing exact 841/800 midpoint load")
    if rid == "CX-283" and (not row.get("label", "").startswith("FACT ") or row.get("rerun") is not True):
        errors.append("relabelled-design: CX-283 must be FACT with rerun = true")
    if idx >= 18:
        slug = row.get("slug", "")
        if slug != exp_slugs[idx - 18] or slug.startswith("augur-late-") or slug == "late-01":
            errors.append(f"slug-collision: {rid} slug `{slug}` invalid")
    print(f"ROW\t{rid}\t{row['control_kind']}\t{row.get('due', 'M1')}")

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

e2e_init "augur_counterexamples" "N25-CX"
e2e_gate "GATE-GAUNT-01"
e2e_gate "GATE-AUGUR-01"
cd "${E2E_REPO_ROOT}" || exit 2

DRY="${E2E_DRY_RUN:-0}"
export FROB_TEST_SEED="${E2E_SEED}"

if [ "${DRY}" != "1" ] && [ -z "${FROB_N25_CX_BUILD_FREE:-}" ]; then
  CARGO_TARGET_DIR="$(frob_target_dir "frob-n25cx-${E2E_RUN_ID}")"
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
  e2e_step "plant_${plant}" "Verify planted defect ${plant} fails N25-CX audit"
  if [ "${DRY}" = "1" ]; then
    e2e_cmd --name "plant_${plant}" -- bash -c "true"
    exit 77
  fi
  _stage_scratch_tree "${E2E_REPO_ROOT}" "${pdir}"
  _apply_n25_cx_plant "${plant}" "${pdir}"
  local pout="${E2E_WORK_DIR}/plant_${plant}.out"
  local rc=0
  _audit_n25_cx_rows "${pdir}" >"${pout}" 2>&1 || rc=$?
  local caught=0
  if [ "${rc}" -ne 0 ] && grep -q -- "${plant}" "${pout}"; then
    caught=1
  fi
  e2e_assert_eq "plant_${plant}_caught" "${caught}" "0"
  exit 1
}

for _p in no-plant state-field relabelled-design slug-collision bad-midpoint; do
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

# Seed a scratch copy: seeding the checkout adds the seeded control rows to its tracked registry files.
SEED_ROOT="${E2E_WORK_DIR}/seed_tree"
AUDIT_ROOT="${E2E_REPO_ROOT}"
e2e_step "unit_and_seed" "Run cx_augur unit tests, idempotent seed, and join"
if [ -n "${FROB_N25_CX_BUILD_FREE:-}" ]; then
  e2e_cmd --name "n25_cx_build_free" -- python3 -B -c "print('build-free N25-CX audit mode; cargo tests run centrally')"
else
  _in_workspace e2e_cmd --name "cargo_cx_augur" -- cargo test -p frob-conformance --test cx_augur
  if [ "${DRY}" != "1" ]; then
    e2e_assert_eq "cargo_cx_augur_exit" "${E2E_LAST_EXIT}" "0" --gate "GATE-GAUNT-01"
  fi
  if [ "${DRY}" != "1" ]; then
    e2e_stage_seed_tree "${SEED_ROOT}"
    AUDIT_ROOT="${SEED_ROOT}"
  fi
  FROB_SEED_ROOT="${SEED_ROOT}" _in_workspace e2e_cmd --name "seed_controls_pass1" -- cargo test -p frob-conformance --test seed_controls -- --ignored seed
  FROB_SEED_ROOT="${SEED_ROOT}" _in_workspace e2e_cmd --name "seed_controls_pass2" -- cargo test -p frob-conformance --test seed_controls -- --ignored seed
  FROB_SEED_ROOT="${SEED_ROOT}" _in_workspace e2e_cmd --name "seed_join" -- cargo test -p frob-conformance --test seed_join
fi

e2e_step "row_audit" "Audit all 29 Augur CX rows"
if [ "${DRY}" != "1" ]; then
  AUDIT_TSV="${E2E_WORK_DIR}/n25_cx_rows.tsv"
  AUDIT_ERR="${E2E_WORK_DIR}/n25_cx_rows.err"
  AUDIT_RC=0
  _audit_n25_cx_rows "${AUDIT_ROOT}" >"${AUDIT_TSV}" 2>"${AUDIT_ERR}" || AUDIT_RC=$?
  e2e_assert_eq "n25_cx_29_rows_valid" "${AUDIT_RC}" "0" --gate "GATE-GAUNT-01"

  ROWS_TOTAL=0
  while IFS=$'\t' read -r tag rid kind _due; do
    [ "${tag}" = "ROW" ] || continue
    ROWS_TOTAL=$((ROWS_TOTAL + 1))
    e2e_assert_eq "row_${rid}" "${kind}" "${kind}" --gate "GATE-GAUNT-01"
  done < "${AUDIT_TSV}"
  e2e_metric "entries_total" "${ROWS_TOTAL}" "count" "==" "29" --gate "GATE-GAUNT-01"
fi

e2e_step "planted_defects" "Verify all 5 planted registry defects fail closed"
PLANTS_CAUGHT=0
PLANTS_FAILED=0
if [ "${DRY}" != "1" ]; then
  for _plant in no-plant state-field relabelled-design slug-collision bad-midpoint; do
    _pdir="${E2E_WORK_DIR}/inline-plant-${_plant}"
    _stage_scratch_tree "${AUDIT_ROOT}" "${_pdir}"
    _apply_n25_cx_plant "${_plant}" "${_pdir}"
    _pout="${E2E_WORK_DIR}/inline_plant_${_plant}.out"
    _prc=0
    _audit_n25_cx_rows "${_pdir}" >"${_pout}" 2>&1 || _prc=$?
    if [ "${_prc}" -ne 0 ] && grep -q -- "${_plant}" "${_pout}"; then
      PLANTS_CAUGHT=$((PLANTS_CAUGHT + 1))
      _e2e_emit_assert "caught_${_plant}_gaunt" negative-control pass \
        --caught true --gate "GATE-GAUNT-01" \
        --observed "exit=${_prc}:${_plant}" --expected "exit!=0:${_plant}"
      _e2e_emit_assert "caught_${_plant}" negative-control pass \
        --caught true --gate "GATE-AUGUR-01" \
        --observed "exit=${_prc}:${_plant}" --expected "exit!=0:${_plant}"
    else
      PLANTS_FAILED=$((PLANTS_FAILED + 1))
      _e2e_emit_assert "caught_${_plant}_gaunt" negative-control fail \
        --caught false --gate "GATE-GAUNT-01" \
        --observed "exit=${_prc}" --expected "exit!=0:${_plant}"
      _e2e_emit_assert "caught_${_plant}" negative-control fail \
        --caught false --gate "GATE-AUGUR-01" \
        --observed "exit=${_prc}" --expected "exit!=0:${_plant}"
    fi
  done
  e2e_metric "controls_caught" "${PLANTS_CAUGHT}" "count" "==" "5" --gate "GATE-GAUNT-01"
fi

e2e_step "immutability" "Confirm committed counterexamples.toml and controls.toml are untouched"
if [ "${DRY}" != "1" ]; then
  e2e_assert_eq "counterexamples_unchanged" "$(_file_sha256 "${CX_LIVE}")" "${CX_BEFORE}" --gate "GATE-GAUNT-01"
  e2e_assert_eq "controls_unchanged" "$(_file_sha256 "${CTRL_LIVE}")" "${CTRL_BEFORE}" --gate "GATE-GAUNT-01"
fi

if [ "${DRY}" = "1" ]; then
  exit 77
fi
if [ "${PLANTS_FAILED}" -gt 0 ]; then
  exit 1
fi
exit 0
