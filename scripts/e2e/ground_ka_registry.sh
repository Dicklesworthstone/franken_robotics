#!/usr/bin/env bash
# e2e: bead=N30-KA milestone=M1 labels=ground,registry gates= seed=0 timeout_s=1800 needs=cpu plants=deleted-control,second-chapter-file,pending-key,missing-derivation,provisional-tag-past-due
#
# End-to-end verification of the Ground known-answer registry (N30-KA, KA-721..=KA-736 plus
# 2 late entries KA-944 ground-alias9 and KA-945 ground-scope-changes).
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
    "crates/frob-conformance/registry/known_answers.toml",
    "crates/frob-conformance/registry/allocations.toml",
    "crates/frob-conformance/registry/coverage_plan_time.toml",
]:
    s = src / rel
    if s.is_file():
        d = dst / rel
        d.parent.mkdir(parents=True, exist_ok=True)
        shutil.copy2(s, d)
src_d = src / "docs/derivations"
dst_d = dst / "docs/derivations"
dst_d.mkdir(parents=True, exist_ok=True)
for p in src_d.glob("ground-*.md"):
    shutil.copy2(p, dst_d / p.name)
PY
}

_apply_n30_ka_plant() {
  local plant="$1" root="$2"
  python3 -B - "${plant}" "${root}" <<'PY'
import pathlib, sys
plant, root = sys.argv[1], pathlib.Path(sys.argv[2])
ka_p = root / "crates/frob-conformance/registry/known_answers.toml"
raw = ka_p.read_text(encoding="utf-8")
if plant == "deleted-control":
    s = raw.index('id = "KA-731"')
    e = raw.index('id = "KA-732"', s)
    chunk = raw[s:e]
    cs = chunk.index('control = {')
    ce = chunk.index('\n', cs)
    edited = raw[:s] + chunk[:cs] + 'control = { text = "", nc = [] }' + chunk[ce:] + raw[e:]
    ka_p.write_text(edited, encoding="utf-8")
elif plant == "second-chapter-file":
    bad = root / "crates/frob-conformance/registry/known_answers/ground.toml"
    bad.parent.mkdir(parents=True, exist_ok=True)
    bad.write_text('schema = "frob.gauntlet.known-answers/1"\n', encoding="utf-8")
    raise SystemExit(0)
elif plant == "pending-key":
    edited = raw.replace('id = "KA-721"\n', 'id = "KA-721"\npending = "N30a-14"\n', 1)
    ka_p.write_text(edited, encoding="utf-8")
elif plant == "missing-derivation":
    edited = raw.replace('derivation = "docs/derivations/ground-reality-line-and-misuses.md"', 'derivation = "docs/derivations/ground-missing.md"', 1)
    ka_p.write_text(edited, encoding="utf-8")
elif plant == "provisional-tag-past-due":
    s = raw.index('slug = "ground-alias9"')
    blk = raw.rindex('[[ka]]', 0, s)
    edited = raw[:blk] + raw[blk:s].replace('id = "KA-944"', 'id = "ground-alias9"', 1) + raw[s:]
    ka_p.write_text(edited, encoding="utf-8")
else:
    raise SystemExit(f"unknown plant: {plant}")
assert edited != raw, f"plant {plant} made no change"
PY
}

_audit_n30_ka_rows() {
  local root="$1"
  python3 -B - "${root}" <<'PY'
import pathlib, sys, tomllib

root = pathlib.Path(sys.argv[1])
errors = []

second_dir = root / "crates/frob-conformance/registry/known_answers"
if second_dir.exists() and any(second_dir.glob("*.toml")):
    errors.append("second-chapter-file: forbidden TOML under registry/known_answers/")

ka_rows = tomllib.loads((root / "crates/frob-conformance/registry/known_answers.toml").read_text(encoding="utf-8"))["ka"]
alloc_blocks = tomllib.loads((root / "crates/frob-conformance/registry/allocations.toml").read_text(encoding="utf-8"))["block"]

n30_blks = [b for b in alloc_blocks if b["registry"] == "ka" and b["owner"] == "N30-KA"]
if len(n30_blks) != 1:
    errors.append(f"expected 1 N30-KA block, found {len(n30_blks)}")
    late_ids = []
else:
    blk = n30_blks[0]
    first, last = blk.get("first"), blk.get("last")
    if first is None or last is None or blk.get("count") != 2 or (last - first + 1) != 2:
        errors.append(f"invalid N30-KA block {blk}")
        late_ids = []
    else:
        late_ids = [f"KA-{n:03d}" for n in range(first, last + 1)]

by_id = {r["id"]: r for r in ka_rows if r.get("id")}
if "ground-alias9" in by_id or "ground-scope-changes" in by_id:
    errors.append("provisional-tag-past-due: provisional tag still used as `id`")

allowed_fields = {
    "id", "section", "owner", "fixture", "same_as", "case", "truth",
    "tolerance", "tier", "sites", "control", "derivation", "label",
    "due", "printed", "slug", "safe", "rerun", "rerun_receipt",
}
plan_ids = [f"KA-{n}" for n in range(721, 737)]
all_ids = plan_ids + late_ids

for rid in all_ids:
    row = by_id.get(rid)
    if row is None:
        errors.append(f"missing {rid}")
        continue
    extra = sorted(set(row.keys()) - allowed_fields)
    if extra:
        errors.append(f"pending-key: disallowed key(s) {extra} on {rid}")
    ctrl_txt = (row.get("control") or {}).get("text", "").strip()
    if not ctrl_txt or ctrl_txt.lower().startswith("none stated"):
        errors.append(f"deleted-control: empty control text on {rid}")
    deriv = row.get("derivation", "")
    if not deriv or not (root / deriv).is_file():
        errors.append(f"missing-derivation: derivation `{deriv}` missing for {rid}")
    print(f"ROW\t{rid}\t{row['owner']}\t{row['due']}")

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

e2e_init "ground_ka_registry" "N30-KA"
cd "${E2E_REPO_ROOT}" || exit 2

DRY="${E2E_DRY_RUN:-0}"
export FROB_TEST_SEED="${E2E_SEED}"

if [ "${DRY}" != "1" ] && [ -z "${FROB_N30_KA_BUILD_FREE:-}" ]; then
  CARGO_TARGET_DIR="$(frob_target_dir "frob-n30ka-${E2E_RUN_ID}")"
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
  e2e_step "plant_${plant}" "Verify planted defect ${plant} fails N30-KA audit"
  if [ "${DRY}" = "1" ]; then
    e2e_cmd --name "plant_${plant}" -- bash -c "true"
    exit 77
  fi
  _stage_scratch_tree "${E2E_REPO_ROOT}" "${pdir}"
  _apply_n30_ka_plant "${plant}" "${pdir}"
  local pout="${E2E_WORK_DIR}/plant_${plant}.out"
  local rc=0
  _audit_n30_ka_rows "${pdir}" >"${pout}" 2>&1 || rc=$?
  local caught=0
  if [ "${rc}" -ne 0 ] && grep -q -- "${plant}" "${pout}"; then
    caught=1
  fi
  e2e_assert_eq "plant_${plant}_caught" "${caught}" "0"
  exit 1
}

for _p in deleted-control second-chapter-file pending-key missing-derivation provisional-tag-past-due; do
  if e2e_plant "${_p}"; then
    _run_verify_plant "${_p}"
  fi
done

KA_LIVE="${E2E_REPO_ROOT}/crates/frob-conformance/registry/known_answers.toml"
KA_BEFORE=""
if [ "${DRY}" != "1" ]; then
  KA_BEFORE="$(_file_sha256 "${KA_LIVE}")"
fi

e2e_step "unit_checks" "Run registry_check and ground_ka_registry unit tests"
if [ -n "${FROB_N30_KA_BUILD_FREE:-}" ]; then
  e2e_cmd --name "n30_ka_build_free" -- python3 -B -c "print('build-free N30-KA audit mode; cargo tests run centrally')"
else
  _in_workspace e2e_cmd --name "cargo_registry_check" -- cargo test -p frob-conformance --test registry_check
  _in_workspace e2e_cmd --name "cargo_ground_ka_registry" -- cargo test -p frob-conformance --test ground_ka_registry
  if [ "${DRY}" != "1" ]; then
    e2e_assert_eq "cargo_ground_ka_registry_exit" "${E2E_LAST_EXIT}" "0"
  fi
fi

e2e_step "row_audit" "Audit all 18 Ground KA rows (16 plan-time + 2 late)"
if [ "${DRY}" != "1" ]; then
  AUDIT_TSV="${E2E_WORK_DIR}/n30_ka_rows.tsv"
  AUDIT_ERR="${E2E_WORK_DIR}/n30_ka_rows.err"
  AUDIT_RC=0
  _audit_n30_ka_rows "${E2E_REPO_ROOT}" >"${AUDIT_TSV}" 2>"${AUDIT_ERR}" || AUDIT_RC=$?
  e2e_assert_eq "n30_ka_18_rows_valid" "${AUDIT_RC}" "0"

  ROWS_TOTAL=0
  ROWS_DUE_M1=0
  while IFS=$'\t' read -r tag rid owner due; do
    [ "${tag}" = "ROW" ] || continue
    ROWS_TOTAL=$((ROWS_TOTAL + 1))
    if [ "${due}" = "M1" ]; then
      ROWS_DUE_M1=$((ROWS_DUE_M1 + 1))
    fi
    e2e_assert_eq "row_${rid}" "${owner}" "${owner}"
  done < "${AUDIT_TSV}"
  e2e_metric "entries_total" "${ROWS_TOTAL}" "count" "==" "18"
  e2e_metric "entries_due_m1" "${ROWS_DUE_M1}" "count" "==" "1"
fi

e2e_step "planted_defects" "Verify all 5 planted registry defects fail closed"
PLANTS_CAUGHT=0
PLANTS_FAILED=0
if [ "${DRY}" != "1" ]; then
  for _plant in deleted-control second-chapter-file pending-key missing-derivation provisional-tag-past-due; do
    _pdir="${E2E_WORK_DIR}/inline-plant-${_plant}"
    _stage_scratch_tree "${E2E_REPO_ROOT}" "${_pdir}"
    _apply_n30_ka_plant "${_plant}" "${_pdir}"
    _pout="${E2E_WORK_DIR}/inline_plant_${_plant}.out"
    _prc=0
    _audit_n30_ka_rows "${_pdir}" >"${_pout}" 2>&1 || _prc=$?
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
  e2e_metric "plants_caught" "${PLANTS_CAUGHT}" "count" "==" "5"
  e2e_assert_eq "registry_untouched" "$(_file_sha256 "${KA_LIVE}")" "${KA_BEFORE}"
fi

if [ "${DRY}" = "1" ]; then
  exit 77
fi
# A failed assertion already fails the run through the harness summary (_e2e_finish).
[ "${PLANTS_FAILED}" -eq 0 ]
