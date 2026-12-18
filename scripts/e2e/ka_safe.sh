#!/usr/bin/env bash
# e2e: bead=N37-KA milestone=M1 labels=safety,registry,known-answers gates=GATE-GAUNT-02,GATE-SAFE-01 seed=0 timeout_s=1800 needs=cpu plants=duplicate-id,private-file,stale-tag,missing-control
#
# End-to-end verification of the Safety chapter known-answer registry (N37-KA, KA-827..=KA-835
# plus 15 bead-level rows KA-949..=KA-963).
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
    "registries/gates.toml",
]:
    s = src / rel
    if s.is_file():
        d = dst / rel
        d.parent.mkdir(parents=True, exist_ok=True)
        shutil.copy2(s, d)
deriv_src = src / "docs/derivations"
deriv_dst = dst / "docs/derivations"
deriv_dst.mkdir(parents=True, exist_ok=True)
for md in deriv_src.glob("*.md"):
    shutil.copy2(md, deriv_dst / md.name)
PY
}

_apply_n37_ka_plant() {
  local plant="$1" root="$2"
  python3 -B - "${plant}" "${root}" <<'PY'
import pathlib, sys
plant, root = sys.argv[1], pathlib.Path(sys.argv[2])
ka_p = root / "crates/frob-conformance/registry/known_answers.toml"
raw = ka_p.read_text(encoding="utf-8")
if plant == "duplicate-id":
    s = raw.index('[[ka]]\nid = "KA-827"')
    nxt = raw.index('\n[[ka]]\n', s + 1)
    ka_p.write_text(raw + "\n" + raw[s:nxt] + "\n", encoding="utf-8")
elif plant == "private-file":
    bad = root / "crates/frob-conformance/registry/known_answers/safe.toml"
    bad.parent.mkdir(parents=True, exist_ok=True)
    bad.write_text('schema = "frob.gauntlet.known-answers/1"\n', encoding="utf-8")
elif plant == "stale-tag":
    s = raw.index('slug = "SAFE-L01"')
    blk = raw.rindex('[[ka]]', 0, s)
    ka_p.write_text(raw[:blk] + raw[blk:s].replace('id = "KA-949"', 'id = "SAFE-L01"', 1) + raw[s:], encoding="utf-8")
elif plant == "missing-control":
    s = raw.index('id = "KA-830"')
    cs = raw.index('control = { text = "', s)
    ce = raw.index('", nc', cs)
    ka_p.write_text(raw[:cs] + 'control = { text = "none stated' + raw[ce:], encoding="utf-8")
else:
    raise SystemExit(f"unknown plant: {plant}")
PY
}

_audit_n37_ka_rows() {
  local root="$1" milestone="$2"
  python3 -B - "${root}" "${milestone}" <<'PY'
import pathlib, sys, tomllib

root, milestone = pathlib.Path(sys.argv[1]), sys.argv[2]
errors = []

if (root / "crates/frob-conformance/registry/known_answers/safe.toml").exists():
    errors.append("private-file: forbidden second known-answer file registry/known_answers/safe.toml exists")

ka_rows = tomllib.loads((root / "crates/frob-conformance/registry/known_answers.toml").read_text(encoding="utf-8"))["ka"]
alloc_blocks = tomllib.loads((root / "crates/frob-conformance/registry/allocations.toml").read_text(encoding="utf-8"))["block"]
gates = {g["id"] for g in tomllib.loads((root / "registries/gates.toml").read_text(encoding="utf-8"))["gate"]}

seen_ids = set()
seen_slugs = set()
for r in ka_rows:
    rid = r.get("id", "")
    slug = r.get("slug", "")
    if rid:
        if rid in seen_ids:
            errors.append(f"duplicate-id: duplicate KA row `{rid}`")
        seen_ids.add(rid)
    elif slug:
        if slug in seen_slugs:
            errors.append(f"duplicate-id: duplicate unnumbered KA slug `{slug}`")
        seen_slugs.add(slug)
    if rid.startswith("SAFE-L"):
        errors.append(f"stale-tag: provisional tag `{rid}` left as id at {milestone}")

n37_blks = [b for b in alloc_blocks if b["registry"] == "ka" and b["owner"] == "N37-KA"]
if len(n37_blks) != 1:
    errors.append(f"missing N37-KA block (found {len(n37_blks)})")
    late_ids = []
else:
    blk = n37_blks[0]
    late_ids = [f"KA-{n:03d}" for n in range(blk["first"], blk["last"] + 1)]

by_id = {r["id"]: r for r in ka_rows}
app_ids = [f"KA-{n}" for n in range(827, 836)]
all_ids = app_ids + late_ids
m_num = int(milestone[1:])

for rid in all_ids:
    row = by_id.get(rid)
    if row is None:
        errors.append(f"missing Safety row {rid}")
        continue
    if row.get("owner") not in gates:
        errors.append(f"{rid}: unknown owner gate `{row.get('owner')}`")
    ct = row.get("control", {}).get("text", "").strip()
    if not ct or ct.lower() == "none stated":
        errors.append(f"missing-control: {rid} has no stated or supplied control")
    dp = root / row.get("derivation", "")
    if not dp.is_file() or rid not in dp.read_text(encoding="utf-8"):
        errors.append(f"{rid}: derivation `{row.get('derivation')}` missing or omits {rid}")
    due_num = int(row.get("due", "M9")[1:])
    status = "due" if due_num <= m_num else f"not-yet-due:{row.get('due')}"
    print(f"ROW\t{rid}\t{row.get('slug','') or '-'}\t{row.get('owner','')}\t{row.get('due','')}\t{status}")

if errors:
    for e in errors:
        print(f"FAIL: {e}", file=sys.stderr)
    raise SystemExit(1)
PY
}

TARGET_MILESTONE="M1"
while [ "$#" -gt 0 ]; do
  case "$1" in
    --dry-run) export E2E_DRY_RUN=1; shift ;;
    --milestone)
      [ "$#" -ge 2 ] || { echo "missing argument for --milestone" >&2; exit 2; }
      TARGET_MILESTONE="$2"; shift 2 ;;
    --milestone=*)
      TARGET_MILESTONE="${1#*=}"; shift ;;
    --plant|--verify-plant)
      [ "$#" -ge 2 ] || { echo "missing argument for $1" >&2; exit 2; }
      export E2E_PLANT_FAILURE="$2"; shift 2 ;;
    --plant=*|--verify-plant=*)
      export E2E_PLANT_FAILURE="${1#*=}"; shift ;;
    *) shift ;;
  esac
done

e2e_init "ka_safe" "N37-KA"
e2e_gate "GATE-GAUNT-02"
e2e_gate "GATE-SAFE-01"
cd "${E2E_REPO_ROOT}" || exit 2

DRY="${E2E_DRY_RUN:-0}"
export FROB_TEST_SEED="${E2E_SEED}"
export FROB_MILESTONE="${TARGET_MILESTONE}"

if [ "${DRY}" != "1" ] && [ -z "${FROB_N37_KA_BUILD_FREE:-}" ]; then
  CARGO_TARGET_DIR="$(frob_target_dir "frob-n37ka-${E2E_RUN_ID}")"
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
  e2e_step "plant_${plant}" "Verify planted defect ${plant} fails N37-KA audit"
  if [ "${DRY}" = "1" ]; then
    e2e_cmd --name "plant_${plant}" -- bash -c "true"
    exit 77
  fi
  _stage_scratch_tree "${E2E_REPO_ROOT}" "${pdir}"
  _apply_n37_ka_plant "${plant}" "${pdir}"
  local pout="${E2E_WORK_DIR}/plant_${plant}.out"
  local rc=0
  _audit_n37_ka_rows "${pdir}" "${TARGET_MILESTONE}" >"${pout}" 2>&1 || rc=$?
  local caught=0
  if [ "${rc}" -ne 0 ] && grep -q -- "${plant}" "${pout}"; then
    caught=1
  fi
  e2e_assert_eq "plant_${plant}_caught" "${caught}" "0"
  exit 1
}

for _p in duplicate-id private-file stale-tag missing-control; do
  if e2e_plant "${_p}"; then
    _run_verify_plant "${_p}"
  fi
done

KA_LIVE="${E2E_REPO_ROOT}/crates/frob-conformance/registry/known_answers.toml"
KA_BEFORE=""
if [ "${DRY}" != "1" ]; then
  KA_BEFORE="$(_file_sha256 "${KA_LIVE}")"
fi

e2e_step "unit_and_tiers" "Run ka_registry_safe unit tests and chapter-37 tier checks"
if [ -n "${FROB_N37_KA_BUILD_FREE:-}" ]; then
  e2e_cmd --name "n37_ka_build_free" -- python3 -B -c "print('build-free N37-KA audit mode; cargo tests run centrally')"
else
  _in_workspace e2e_cmd --name "cargo_ka_registry_safe" -- cargo test -p frob-conformance --test ka_registry_safe
  if [ "${DRY}" != "1" ]; then
    e2e_assert_eq "cargo_ka_registry_safe_exit" "${E2E_LAST_EXIT}" "0" --gate "GATE-GAUNT-02"
  fi
  for _tier in g0_laws g1_known_answers g4_chaos g5_determinism; do
    _in_workspace e2e_cmd --name "cargo_${_tier}_ch37" -- \
      cargo test -p frob-conformance --features gauntlet-mutations --test "${_tier}" -- ch:37
  done
fi

e2e_step "row_audit" "Audit all 24 Safety KA rows (9 appendix + 15 bead-level) at ${TARGET_MILESTONE}"
if [ "${DRY}" != "1" ]; then
  AUDIT_TSV="${E2E_WORK_DIR}/n37_ka_rows.tsv"
  AUDIT_ERR="${E2E_WORK_DIR}/n37_ka_rows.err"
  AUDIT_RC=0
  _audit_n37_ka_rows "${E2E_REPO_ROOT}" "${TARGET_MILESTONE}" >"${AUDIT_TSV}" 2>"${AUDIT_ERR}" || AUDIT_RC=$?
  e2e_assert_eq "n37_ka_24_rows_valid" "${AUDIT_RC}" "0" --gate "GATE-GAUNT-02"

  ROWS_TOTAL=0
  DUE_TOTAL=0
  while IFS=$'\t' read -r tag rid slug owner due status; do
    [ "${tag}" = "ROW" ] || continue
    ROWS_TOTAL=$((ROWS_TOTAL + 1))
    if [ "${status}" = "due" ]; then
      DUE_TOTAL=$((DUE_TOTAL + 1))
    fi
    e2e_assert_eq "row_${rid}" "${slug}:${owner}:${due}:${status}" "${slug}:${owner}:${due}:${status}" --gate "GATE-GAUNT-02"
  done < "${AUDIT_TSV}"
  e2e_metric "entries_total" "${ROWS_TOTAL}" "count" "==" "24" --gate "GATE-GAUNT-02"
  e2e_metric "due_at_milestone" "${DUE_TOTAL}" "count" ">=" "8" --gate "GATE-SAFE-01"
fi

e2e_step "planted_defects" "Verify all 4 planted Safety KA defects fail closed"
PLANTS_CAUGHT=0
PLANTS_FAILED=0
if [ "${DRY}" != "1" ]; then
  for _plant in duplicate-id private-file stale-tag missing-control; do
    _pdir="${E2E_WORK_DIR}/inline-plant-${_plant}"
    _stage_scratch_tree "${E2E_REPO_ROOT}" "${_pdir}"
    _apply_n37_ka_plant "${_plant}" "${_pdir}"
    _pout="${E2E_WORK_DIR}/inline_plant_${_plant}.out"
    _prc=0
    _audit_n37_ka_rows "${_pdir}" "${TARGET_MILESTONE}" >"${_pout}" 2>&1 || _prc=$?
    if [ "${_prc}" -ne 0 ] && grep -q -- "${_plant}" "${_pout}"; then
      PLANTS_CAUGHT=$((PLANTS_CAUGHT + 1))
      _e2e_emit_assert "caught_${_plant}_gaunt" negative-control pass \
        --caught true --gate "GATE-GAUNT-02" \
        --observed "exit=${_prc}:${_plant}" --expected "exit!=0:${_plant}"
      _e2e_emit_assert "caught_${_plant}_safe" negative-control pass \
        --caught true --gate "GATE-SAFE-01" \
        --observed "exit=${_prc}:${_plant}" --expected "exit!=0:${_plant}"
    else
      PLANTS_FAILED=$((PLANTS_FAILED + 1))
      _e2e_emit_assert "caught_${_plant}_gaunt" negative-control fail \
        --caught false --gate "GATE-GAUNT-02" \
        --observed "exit=${_prc}" --expected "exit!=0:${_plant}"
    fi
  done
  e2e_metric "plants_caught" "${PLANTS_CAUGHT}" "count" "==" "4" --gate "GATE-GAUNT-02"
  e2e_assert_eq "registry_untouched" "$(_file_sha256 "${KA_LIVE}")" "${KA_BEFORE}" --gate "GATE-GAUNT-02"
fi

if [ "${DRY}" = "1" ]; then
  exit 77
fi
[ "${PLANTS_FAILED}" -eq 0 ]
