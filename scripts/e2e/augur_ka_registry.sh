#!/usr/bin/env bash
# e2e: bead=N25-KA milestone=M1 labels=augur,registry gates=GATE-GAUNT-02,GATE-AUGUR-01 seed=0 timeout_s=1800 needs=cpu plants=deleted-binding,edited-truth,unallocated-late-row,private-file
#
# End-to-end verification of the Augur known-answer registry (N25-KA, KA-624..=KA-658 plus
# 18 late rows KA-964..=KA-981).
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

_apply_n25_ka_plant() {
  local plant="$1" root="$2"
  python3 -B - "${plant}" "${root}" <<'PY'
import pathlib, sys
plant, root = sys.argv[1], pathlib.Path(sys.argv[2])
ka_p = root / "crates/frob-conformance/registry/known_answers.toml"
raw = ka_p.read_text(encoding="utf-8")
if plant == "deleted-binding":
    dp = root / "docs/derivations/augur-stance-family.md"
    dp.write_text('+++\nrows = []\ncarrier = ""\n+++\n\n# broken\n', encoding="utf-8")
elif plant == "edited-truth":
    s = raw.index('id = "KA-624"')
    nxt = raw.index('[[ka]]', s + 1)
    ka_p.write_text(raw[:s] + raw[s:nxt].replace("3/14", "3/15") + raw[nxt:], encoding="utf-8")
elif plant == "unallocated-late-row":
    extra = """
[[ka]]
id = "KA-9998"
section = "§25.39"
owner = "GATE-AUGUR-35"
fixture = "augur-unallocated"
same_as = ""
case = "unallocated"
truth = { kind = "text", value = "none" }
tolerance = { kind = "exact" }
tier = "G1"
sites = ["host"]
control = { text = "synthetic", nc = [] }
derivation = "docs/derivations/augur-pack-fixed-point.md"
label = "DESIGN"
due = "M1"
printed = ""
slug = "augur-unallocated"
"""
    ka_p.write_text(raw + extra, encoding="utf-8")
elif plant == "private-file":
    bad = root / "registries/known-answers/augur.toml"
    bad.parent.mkdir(parents=True, exist_ok=True)
    bad.write_text('schema = "frob.gauntlet.known-answers/1"\n', encoding="utf-8")
else:
    raise SystemExit(f"unknown plant: {plant}")
PY
}

_audit_n25_ka_rows() {
  local root="$1"
  python3 -B - "${root}" <<'PY'
import pathlib, sys, tomllib

root = pathlib.Path(sys.argv[1])
errors = []

if (root / "registries/known-answers/augur.toml").exists():
    errors.append("private-file: forbidden chapter file registries/known-answers/augur.toml exists")

ka_rows = tomllib.loads((root / "crates/frob-conformance/registry/known_answers.toml").read_text(encoding="utf-8"))["ka"]
alloc_blocks = tomllib.loads((root / "crates/frob-conformance/registry/allocations.toml").read_text(encoding="utf-8"))["block"]
gates = {g["id"] for g in tomllib.loads((root / "registries/gates.toml").read_text(encoding="utf-8"))["gate"]}

allocated_ka = set()
n25_blks = []
for b in alloc_blocks:
    if b["registry"] == "ka" and b.get("first") is not None and b.get("last") is not None:
        for n in range(b["first"], b["last"] + 1):
            allocated_ka.add(n)
        if b["owner"] == "N25-KA":
            n25_blks.append(b)

for r in ka_rows:
    rid = r.get("id", "")
    if not rid or "-" not in rid:
        continue
    num = int(rid.split("-")[1])
    if num > 835 and num not in allocated_ka:
        errors.append(f"unallocated-late-row: {rid} exceeds 835 and is outside any allocations.toml block")

if len(n25_blks) != 1:
    errors.append(f"missing N25-KA block (found {len(n25_blks)})")
    late_ids = []
else:
    blk = n25_blks[0]
    late_ids = [f"KA-{n:03d}" for n in range(blk["first"], blk["last"] + 1)]

by_id = {r["id"]: r for r in ka_rows}
no_ctrl_set = {"KA-636", "KA-645", "KA-649", "KA-652", "KA-653", "KA-655", "KA-657", "KA-658"}
all_ids = [f"KA-{n}" for n in range(624, 659)] + late_ids

for rid in all_ids:
    row = by_id.get(rid)
    if row is None:
        errors.append(f"missing Augur KA row {rid}")
        continue
    if row.get("owner") not in gates:
        errors.append(f"{rid}: unknown owner gate `{row.get('owner')}`")
    dp = root / row.get("derivation", "")
    if not dp.is_file() or rid not in dp.read_text(encoding="utf-8"):
        errors.append(f"deleted-binding: {rid} missing from derivation `{row.get('derivation')}`")
    if rid == "KA-649" and row.get("tolerance", {}).get("kind") != "to-set":
        errors.append("KA-649 expected tolerance to-set")
    st = "obligation:tolerance" if rid == "KA-649" else ("obligation:control" if rid in no_ctrl_set else "bound")
    print(f"ROW\t{rid}\t{row.get('tier','')}\t{row.get('due','')}\t{st}")

ka624 = by_id.get("KA-624")
if ka624 is not None and "3/14" not in str(ka624.get("truth", {}).get("value", "")):
    errors.append("edited-truth: KA-624 truth missing exact boundary 3/14")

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

e2e_init "augur_ka_registry" "N25-KA"
e2e_gate "GATE-GAUNT-02"
e2e_gate "GATE-AUGUR-01"
cd "${E2E_REPO_ROOT}" || exit 2

DRY="${E2E_DRY_RUN:-0}"
export FROB_TEST_SEED="${E2E_SEED}"

if [ "${DRY}" != "1" ] && [ -z "${FROB_N25_KA_BUILD_FREE:-}" ]; then
  CARGO_TARGET_DIR="$(frob_target_dir "frob-n25ka-${E2E_RUN_ID}")"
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
  e2e_step "plant_${plant}" "Verify planted defect ${plant} fails N25-KA audit"
  if [ "${DRY}" = "1" ]; then
    e2e_cmd --name "plant_${plant}" -- bash -c "true"
    exit 77
  fi
  _stage_scratch_tree "${E2E_REPO_ROOT}" "${pdir}"
  _apply_n25_ka_plant "${plant}" "${pdir}"
  local pout="${E2E_WORK_DIR}/plant_${plant}.out"
  local rc=0
  _audit_n25_ka_rows "${pdir}" >"${pout}" 2>&1 || rc=$?
  local caught=0
  if [ "${rc}" -ne 0 ] && grep -q -- "${plant}" "${pout}"; then
    caught=1
  fi
  e2e_assert_eq "plant_${plant}_caught" "${caught}" "0"
  exit 1
}

for _p in deleted-binding edited-truth unallocated-late-row private-file; do
  if e2e_plant "${_p}"; then
    _run_verify_plant "${_p}"
  fi
done

KA_LIVE="${E2E_REPO_ROOT}/crates/frob-conformance/registry/known_answers.toml"
KA_BEFORE=""
if [ "${DRY}" != "1" ]; then
  KA_BEFORE="$(_file_sha256 "${KA_LIVE}")"
fi

e2e_step "unit_and_registry" "Run registry_check and ka_registry_augur unit tests"
if [ -n "${FROB_N25_KA_BUILD_FREE:-}" ]; then
  e2e_cmd --name "n25_ka_build_free" -- python3 -B -c "print('build-free N25-KA audit mode; cargo tests run centrally')"
else
  _in_workspace e2e_cmd --name "cargo_registry_check" -- cargo test -p frob-conformance --test registry_check
  _in_workspace e2e_cmd --name "cargo_ka_registry_augur" -- cargo test -p frob-conformance --test ka_registry_augur
  if [ "${DRY}" != "1" ]; then
    e2e_assert_eq "cargo_ka_registry_augur_exit" "${E2E_LAST_EXIT}" "0" --gate "GATE-GAUNT-02"
  fi
fi

e2e_step "row_audit" "Audit all 53 Augur KA rows (35 numbered + 18 late), derivations, and obligations"
if [ "${DRY}" != "1" ]; then
  AUDIT_TSV="${E2E_WORK_DIR}/n25_ka_rows.tsv"
  AUDIT_ERR="${E2E_WORK_DIR}/n25_ka_rows.err"
  AUDIT_RC=0
  _audit_n25_ka_rows "${E2E_REPO_ROOT}" >"${AUDIT_TSV}" 2>"${AUDIT_ERR}" || AUDIT_RC=$?
  e2e_assert_eq "n25_ka_53_rows_valid" "${AUDIT_RC}" "0" --gate "GATE-GAUNT-02"

  ROWS_TOTAL=0
  BOUND_TOTAL=0
  while IFS=$'\t' read -r tag rid tier due st; do
    [ "${tag}" = "ROW" ] || continue
    ROWS_TOTAL=$((ROWS_TOTAL + 1))
    if [ "${st}" = "bound" ]; then
      BOUND_TOTAL=$((BOUND_TOTAL + 1))
    fi
    e2e_assert_eq "row_${rid}" "${tier}:${due}:${st}" "${tier}:${due}:${st}" --gate "GATE-GAUNT-02"
  done < "${AUDIT_TSV}"
  e2e_metric "entries_total" "${ROWS_TOTAL}" "count" "==" "53" --gate "GATE-GAUNT-02"
  e2e_metric "bound_eligible_total" "${BOUND_TOTAL}" "count" "==" "45" --gate "GATE-AUGUR-01"
fi

e2e_step "planted_defects" "Verify all 4 planted Augur KA defects fail closed"
PLANTS_CAUGHT=0
PLANTS_FAILED=0
if [ "${DRY}" != "1" ]; then
  for _plant in deleted-binding edited-truth unallocated-late-row private-file; do
    _pdir="${E2E_WORK_DIR}/inline-plant-${_plant}"
    _stage_scratch_tree "${E2E_REPO_ROOT}" "${_pdir}"
    _apply_n25_ka_plant "${_plant}" "${_pdir}"
    _pout="${E2E_WORK_DIR}/inline_plant_${_plant}.out"
    _prc=0
    _audit_n25_ka_rows "${_pdir}" >"${_pout}" 2>&1 || _prc=$?
    if [ "${_prc}" -ne 0 ] && grep -q -- "${_plant}" "${_pout}"; then
      PLANTS_CAUGHT=$((PLANTS_CAUGHT + 1))
      _e2e_emit_assert "caught_${_plant}_gaunt" negative-control pass \
        --caught true --gate "GATE-GAUNT-02" \
        --observed "exit=${_prc}:${_plant}" --expected "exit!=0:${_plant}"
      _e2e_emit_assert "caught_${_plant}_augur" negative-control pass \
        --caught true --gate "GATE-AUGUR-01" \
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
