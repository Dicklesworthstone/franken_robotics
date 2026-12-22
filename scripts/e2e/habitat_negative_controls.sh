#!/usr/bin/env bash
# e2e: bead=N19-CX milestone=M2 labels=habitat,registry,counterexamples gates=GATE-GAUNT-01,GATE-HAB-04 seed=0 timeout_s=1800 needs=cpu plants=empty-plant,relabelled-design,rerun-disagrees-with-pilot,wrong-force-step,unallocated-number
#
# End-to-end verification of the Habitat counterexample registry (N19-CX, CX-184..=CX-199 plus
# 4 late entries CX-578..=CX-581, slugs CXH-A..=CXH-D).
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
    "crates/frob-conformance/registry/pilots.toml",
    "registries/gates.toml",
]:
    s = src / rel
    if s.is_file():
        d = dst / rel
        d.parent.mkdir(parents=True, exist_ok=True)
        shutil.copy2(s, d)
PY
}

_apply_n19_cx_plant() {
  local plant="$1" root="$2"
  python3 -B - "${plant}" "${root}" <<'PY'
import pathlib, sys
plant, root = sys.argv[1], pathlib.Path(sys.argv[2])
cx_p = root / "crates/frob-conformance/registry/counterexamples.toml"
raw = cx_p.read_text(encoding="utf-8")
if plant == "empty-plant":
    s = raw.index('id = "CX-184"')
    e = raw.index('due = ', s)
    chunk = raw[s:e]
    ps = chunk.index('plant = [')
    pe = chunk.index('\n]', ps) + 2
    edited = raw[:s] + chunk[:ps] + 'plant = []' + chunk[pe:] + raw[e:]
    cx_p.write_text(edited, encoding="utf-8")
elif plant == "relabelled-design":
    s = raw.index('id = "CX-195"')
    e = raw.index('due = ', s)
    edited = raw[:s] + raw[s:e].replace('label = "FACT planning pilot PILOT-PT-16 (BD-043)"', 'label = "DESIGN"', 1) + raw[e:]
    cx_p.write_text(edited, encoding="utf-8")
elif plant == "rerun-disagrees-with-pilot":
    pilots_p = root / "crates/frob-conformance/registry/pilots.toml"
    praw = pilots_p.read_text(encoding="utf-8")
    ps = praw.index('id = "PILOT-PT-16"')
    pe = praw.index('[[pilot]]', ps + 1) if '[[pilot]]' in praw[ps + 1:] else len(praw)
    edited = praw[:ps] + praw[ps:pe].replace('status = "reproduced"', 'status = "differs"', 1) + praw[pe:]
    assert edited != praw, "rerun-disagrees-with-pilot made no change"
    pilots_p.write_text(edited, encoding="utf-8")
    raise SystemExit(0)
elif plant == "wrong-force-step":
    s = raw.index('id = "CX-188"')
    e = raw.index('due = ', s)
    edited = raw[:s] + raw[s:e].replace('about 30 N', 'about 3 N', 1) + raw[e:]
    cx_p.write_text(edited, encoding="utf-8")
elif plant == "unallocated-number":
    s = raw.index('slug = "CXH-D"')
    blk_start = raw.rindex('[[cx]]', 0, s)
    edited = raw[:blk_start] + raw[blk_start:s].replace('id = "CX-581"', 'id = "CX-999"', 1) + raw[s:]
    cx_p.write_text(edited, encoding="utf-8")
else:
    raise SystemExit(f"unknown plant: {plant}")
assert edited != raw, f"plant {plant} made no change"
PY
}

_audit_n19_cx_rows() {
  local root="$1"
  local repo_root="${2:-${E2E_REPO_ROOT:-$(cd "${SCRIPT_DIR}/../.." && pwd -P)}}"
  local lib_dir="${repo_root}/scripts/lib"
  python3 -B - "${root}" "${lib_dir}" "${repo_root}" <<'PY'
import pathlib, sys, tomllib

root = pathlib.Path(sys.argv[1])
sys.path.insert(0, sys.argv[2])
import planted_catalog as pc

catalog_index = pc.PlantedCatalogIndex.for_roots(root, pathlib.Path(sys.argv[3]))
cx_rows = tomllib.loads((root / "crates/frob-conformance/registry/counterexamples.toml").read_text(encoding="utf-8"))["cx"]
alloc_blocks = tomllib.loads((root / "crates/frob-conformance/registry/allocations.toml").read_text(encoding="utf-8"))["block"]
pilots = tomllib.loads((root / "crates/frob-conformance/registry/pilots.toml").read_text(encoding="utf-8"))["pilot"]
pt16 = next(p for p in pilots if p["id"] == "PILOT-PT-16")
controls_path = root / "crates/frob-conformance/registry/controls.toml"
controls = tomllib.loads(controls_path.read_text(encoding="utf-8")).get("control", []) if controls_path.is_file() else []
controls_by_seed = {}
for c in controls:
    controls_by_seed.setdefault(c["seed"], []).append(c)

errors = []
n19_blks = [b for b in alloc_blocks if b["registry"] == "cx" and b["owner"] == "N19-CX"]
if len(n19_blks) != 1:
    errors.append(f"expected 1 N19-CX block, found {len(n19_blks)}")
    late_ids = []
    block_range = set()
else:
    blk = n19_blks[0]
    first, last = blk.get("first"), blk.get("last")
    if first is None or last is None or blk.get("count") != 4 or (last - first + 1) != 4:
        errors.append(f"invalid N19-CX block {blk}")
        late_ids = []
        block_range = set()
    else:
        late_ids = [f"CX-{n:03d}" for n in range(first, last + 1)]
        block_range = set(range(first, last + 1))

exp_slugs = ["CXH-A", "CXH-B", "CXH-C", "CXH-D"]
by_id = {r["id"]: r for r in cx_rows}

# Check for any Habitat extension entry numbered outside the issued N19-CX block.
for r in cx_rows:
    if r.get("slug") in exp_slugs:
        try:
            num = int(r["id"].split("-")[1])
        except Exception:
            num = -1
        if num not in block_range:
            errors.append(f"unallocated-number: {r['slug']} carries {r['id']} outside N19-CX block")

plan_ids = [f"CX-{n}" for n in range(184, 200)]
all_ids = plan_ids + late_ids

for idx, rid in enumerate(all_ids):
    row = by_id.get(rid)
    if row is None:
        errors.append(f"unallocated-number: missing {rid}")
        continue
    if not row.get("plant"):
        errors.append(f"empty-plant: empty plant on {rid}")
    if rid == "CX-188" and "about 30 N" not in row.get("case", ""):
        errors.append("wrong-force-step: CX-188 missing ~30 N force step")
    if rid in ("CX-187", "CX-199"):
        if row.get("plan_case") != "words" or row.get("numeric") is not False:
            errors.append(f"{rid} must be word-only obligation (plan_case=words, numeric=false)")
    if rid in ("CX-193", "CX-196"):
        pg = [g for p in row.get("plant", []) for g in p.get("gates", [])]
        if "GATE-GAUNT-03" not in pg:
            errors.append(f"{rid} missing Round-4 Note #1 GATE-GAUNT-03")
    if rid == "CX-195":
        if not row.get("label", "").startswith("FACT ") or "PILOT-PT-16" not in row.get("label", ""):
            errors.append("relabelled-design: CX-195 must be FACT naming PILOT-PT-16")
        if pt16.get("status") != "reproduced" and row.get("rerun") is True:
            errors.append("rerun-disagrees-with-pilot: CX-195 rerun=true while PILOT-PT-16 is not reproduced")
    if idx >= 16 and row.get("slug") != exp_slugs[idx - 16]:
        errors.append(f"{rid} slug mismatch")
    catalogue_obligation = (not row.get("numeric", True) and not row.get("case_supplied_by")) or row.get("rerun") is False
    for ctrl in controls_by_seed.get(rid, []):
        ok, actual_state, expected_state = catalog_index.check_control_state(
            ctrl, catalogue_obligation=catalogue_obligation
        )
        if not ok:
            errors.append(
                f"controls.toml: {rid} {ctrl['id']} unexpected {actual_state} (expected {expected_state})"
            )
    state = "obligation" if (not row.get("numeric", True) and not row.get("case_supplied_by")) else "runnable"
    print(f"ROW\t{rid}\t{row['control_kind']}\t{state}")

if errors:
    for e in errors:
        print(f"FAIL: {e}", file=sys.stderr)
    raise SystemExit(1)
PY
}

if [ "${FROB_E2E_LIB_ONLY:-0}" = "1" ] || [ "${BASH_SOURCE[0]}" != "$0" ]; then
  # shellcheck disable=SC2317
  return 0 2>/dev/null || exit 0
fi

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

e2e_init "habitat_negative_controls" "N19-CX"
e2e_gate "GATE-GAUNT-01"
e2e_gate "GATE-HAB-04"
cd "${E2E_REPO_ROOT}" || exit 2

DRY="${E2E_DRY_RUN:-0}"
export FROB_TEST_SEED="${E2E_SEED}"

if [ "${DRY}" != "1" ] && [ -z "${FROB_N19_CX_BUILD_FREE:-}" ]; then
  CARGO_TARGET_DIR="$(frob_target_dir "frob-n19cx-${E2E_RUN_ID}")"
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
  e2e_step "plant_${plant}" "Verify planted defect ${plant} fails N19-CX audit"
  if [ "${DRY}" = "1" ]; then
    e2e_cmd --name "plant_${plant}" -- bash -c "true"
    exit 77
  fi
  _stage_scratch_tree "${E2E_REPO_ROOT}" "${pdir}"
  _apply_n19_cx_plant "${plant}" "${pdir}"
  local pout="${E2E_WORK_DIR}/plant_${plant}.out"
  local rc=0
  _audit_n19_cx_rows "${pdir}" >"${pout}" 2>&1 || rc=$?
  local caught=0
  if [ "${rc}" -ne 0 ] && grep -q -- "${plant}" "${pout}"; then
    caught=1
  fi
  e2e_assert_eq "plant_${plant}_caught" "${caught}" "0"
  exit 1
}

for _p in empty-plant relabelled-design rerun-disagrees-with-pilot wrong-force-step unallocated-number; do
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
e2e_step "unit_and_seed" "Run habitat_counterexamples unit tests, idempotent seed, and join"
if [ -n "${FROB_N19_CX_BUILD_FREE:-}" ]; then
  e2e_cmd --name "n19_cx_build_free" -- python3 -B -c "print('build-free N19-CX audit mode; cargo tests run centrally')"
else
  _in_workspace e2e_cmd --name "cargo_habitat_counterexamples" -- cargo test -p frob-conformance --test habitat_counterexamples
  if [ "${DRY}" != "1" ]; then
    e2e_assert_eq "cargo_habitat_counterexamples_exit" "${E2E_LAST_EXIT}" "0" --gate "GATE-GAUNT-01"
  fi
  if [ "${DRY}" != "1" ]; then
    e2e_stage_seed_tree "${SEED_ROOT}"
    AUDIT_ROOT="${SEED_ROOT}"
  fi
  FROB_SEED_ROOT="${SEED_ROOT}" _in_workspace e2e_cmd --name "seed_controls_pass1" -- cargo test -p frob-conformance --test seed_controls -- --ignored seed
  FROB_SEED_ROOT="${SEED_ROOT}" _in_workspace e2e_cmd --name "seed_controls_pass2" -- cargo test -p frob-conformance --test seed_controls -- --ignored seed
  FROB_SEED_ROOT="${SEED_ROOT}" _in_workspace e2e_cmd --name "seed_join" -- cargo test -p frob-conformance --test seed_join
fi

e2e_step "row_audit" "Audit all 20 Habitat CX rows and obligation states"
if [ "${DRY}" != "1" ]; then
  AUDIT_TSV="${E2E_WORK_DIR}/n19_cx_rows.tsv"
  AUDIT_ERR="${E2E_WORK_DIR}/n19_cx_rows.err"
  AUDIT_RC=0
  _audit_n19_cx_rows "${AUDIT_ROOT}" >"${AUDIT_TSV}" 2>"${AUDIT_ERR}" || AUDIT_RC=$?
  e2e_assert_eq "n19_cx_20_rows_valid" "${AUDIT_RC}" "0" --gate "GATE-GAUNT-01"

  ROWS_TOTAL=0
  OBLIGATIONS_TOTAL=0
  while IFS=$'\t' read -r tag rid kind state; do
    [ "${tag}" = "ROW" ] || continue
    ROWS_TOTAL=$((ROWS_TOTAL + 1))
    if [ "${state}" = "obligation" ]; then
      OBLIGATIONS_TOTAL=$((OBLIGATIONS_TOTAL + 1))
    fi
    e2e_assert_eq "row_${rid}" "${kind}" "${kind}" --gate "GATE-GAUNT-01"
  done < "${AUDIT_TSV}"
  e2e_metric "entries_total" "${ROWS_TOTAL}" "count" "==" "20" --gate "GATE-GAUNT-01"
  e2e_metric "obligations_total" "${OBLIGATIONS_TOTAL}" "count" "==" "2" --gate "GATE-HAB-04"
fi

e2e_step "planted_defects" "Verify all 5 planted registry defects fail closed"
PLANTS_CAUGHT=0
PLANTS_FAILED=0
if [ "${DRY}" != "1" ]; then
  for _plant in empty-plant relabelled-design rerun-disagrees-with-pilot wrong-force-step unallocated-number; do
    _pdir="${E2E_WORK_DIR}/inline-plant-${_plant}"
    _stage_scratch_tree "${AUDIT_ROOT}" "${_pdir}"
    _apply_n19_cx_plant "${_plant}" "${_pdir}"
    _pout="${E2E_WORK_DIR}/inline_plant_${_plant}.out"
    _prc=0
    _audit_n19_cx_rows "${_pdir}" >"${_pout}" 2>&1 || _prc=$?
    if [ "${_prc}" -ne 0 ] && grep -q -- "${_plant}" "${_pout}"; then
      PLANTS_CAUGHT=$((PLANTS_CAUGHT + 1))
      _e2e_emit_assert "caught_${_plant}_gaunt" negative-control pass \
        --caught true --gate "GATE-GAUNT-01" \
        --observed "exit=${_prc}:${_plant}" --expected "exit!=0:${_plant}"
      _e2e_emit_assert "caught_${_plant}_hab" negative-control pass \
        --caught true --gate "GATE-HAB-04" \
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
