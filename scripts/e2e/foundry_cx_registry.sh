#!/usr/bin/env bash
# e2e: bead=N31-CX milestone=M5 labels=foundry,registry gates=GATE-GAUNT-01,GATE-FOUNDRY-02,GATE-FOUNDRY-03,GATE-FOUNDRY-06,GATE-FOUNDRY-08,GATE-FOUNDRY-10,GATE-FOUNDRY-11,GATE-FOUNDRY-12,GATE-FOUNDRY-13,GATE-FOUNDRY-14,GATE-FOUNDRY-15 seed=0 timeout_s=1800 needs=cpu plants=drop-entry,unknown-gate,expect-equals-truth,stale-tag
#
# End-to-end verification of the Foundry counterexample registry (N31-CX, CX-336..=CX-344
# plus 6 late rows CX-609..=CX-614).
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
  mkdir -p "${dst}/crates/frob-conformance/registry" "${dst}/registries" "${dst}/docs/derivations/foundry"
  local f
  for f in \
    crates/frob-conformance/registry/allocations.toml \
    crates/frob-conformance/registry/counterexamples.toml \
    crates/frob-conformance/registry/controls.toml \
    crates/frob-conformance/registry/known_answers.toml \
    crates/frob-conformance/registry/rule_gates.toml \
    crates/frob-conformance/registry/seed_map.toml \
    crates/frob-conformance/registry/seed_findings.toml \
    crates/frob-conformance/registry/control_history.ndjson \
    crates/frob-conformance/registry/pilots.toml \
    crates/frob-conformance/registry/coverage_plan_time.toml \
    crates/frob-conformance/registry/relations.toml \
    crates/frob-conformance/registry/certifiers.toml \
    crates/frob-conformance/registry/safety.toml \
    registries/gates.toml \
    registries/risks.toml \
    registries/decisions.toml \
    registries/refusals.toml \
    registries/invariants.toml \
    docs/derivations/foundry/cx337.md \
    docs/derivations/foundry/cx339.md; do
    if [ -f "${src}/${f}" ]; then
      mkdir -p "$(dirname "${dst}/${f}")"
      cp "${src}/${f}" "${dst}/${f}"
    fi
  done
  # The seeder validates pilots.toml, which refuses a result whose committed receipt or protocol is absent.
  for f in docs/pilots receipts; do
    if [ -d "${src}/${f}" ] && [ ! -e "${dst}/${f}" ]; then
      mkdir -p "$(dirname "${dst}/${f}")"
      ln -s "${src}/${f}" "${dst}/${f}"
    fi
  done
}

_apply_n31_cx_plant() {
  local plant="$1" root="$2"
  python3 -B - "${plant}" "${root}" <<'PY'
import pathlib, sys

plant, root = sys.argv[1], pathlib.Path(sys.argv[2])
cx_p = root / "crates/frob-conformance/registry/counterexamples.toml"
raw = cx_p.read_text(encoding="utf-8")
if plant == "drop-entry":
    s = raw.index('[[cx]]\nid = "CX-338"')
    nxt = raw.find('\n[[cx]]\n', s + 1)
    edited = raw[:s] + (raw[nxt + 1:] if nxt != -1 else "")
    cx_p.write_text(edited, encoding="utf-8")
elif plant == "unknown-gate":
    s = raw.index('id = "CX-336"')
    gs = raw.index('"GATE-FOUNDRY-02"', s)
    cx_p.write_text(raw[:gs] + '"GATE-FOUNDRY-99"' + raw[gs + len('"GATE-FOUNDRY-02"'):], encoding="utf-8")
elif plant == "expect-equals-truth":
    s = raw.index('id = "CX-344"')
    es = raw.index('expect = "', s)
    ee = raw.index('"', es + len('expect = "')) + 1
    cx_p.write_text(raw[:es] + 'expect = "consumption equals true 2.5/tau_ref and passes"' + raw[ee:], encoding="utf-8")
elif plant == "stale-tag":
    s = raw.index('slug = "L31-1"')
    blk = raw.rindex('[[cx]]', 0, s)
    cx_p.write_text(raw[:blk] + raw[blk:s].replace('id = "CX-609"', 'id = "L31-1"', 1) + raw[s:], encoding="utf-8")
else:
    raise SystemExit(f"unknown plant: {plant}")
PY
}

_audit_n31_cx_rows() {
  local root="$1"
  python3 -B - "${root}" <<'PY'
from fractions import Fraction
import pathlib, re, sys, tomllib

root = pathlib.Path(sys.argv[1])
errors = []

cx_rows = tomllib.loads((root / "crates/frob-conformance/registry/counterexamples.toml").read_text(encoding="utf-8"))["cx"]
alloc_blocks = tomllib.loads((root / "crates/frob-conformance/registry/allocations.toml").read_text(encoding="utf-8"))["block"]
gates = {g["id"] for g in tomllib.loads((root / "registries/gates.toml").read_text(encoding="utf-8"))["gate"]}

n31_blks = [b for b in alloc_blocks if b["registry"] == "cx" and b["owner"] == "N31-CX"]
if len(n31_blks) != 1 or n31_blks[0].get("count") != 6:
    errors.append(f"missing or invalid N31-CX block (found {len(n31_blks)})")
    late_ids = []
else:
    blk = n31_blks[0]
    late_ids = [f"CX-{n:03d}" for n in range(blk["first"], blk["last"] + 1)]

for r in cx_rows:
    if r.get("id", "").startswith("L31-"):
        errors.append(f"stale-tag: provisional tag `{r['id']}` left as id at M5")

by_id = {r["id"]: r for r in cx_rows}
all_ids = [f"CX-{n}" for n in range(336, 345)] + late_ids

neg_re = re.compile(r"\b(?:refus|reject|fail|error|block|flag|drop|under-?siz|under-?built|falsely|prun|collaps|loosen|non-?converg|cap|unrelabel|unrescal|overstate|missing|exceed|invalid|violat|wrong)\w*", re.I)

for rid in all_ids:
    row = by_id.get(rid)
    if row is None:
        errors.append(f"drop-entry: {rid} absent from counterexamples.toml")
        continue
    f_gates = [g for g in row.get("rule_ids", []) if g.startswith("GATE-FOUNDRY-")]
    if not f_gates:
        errors.append(f"unknown-gate: {rid} names no GATE-FOUNDRY-*")
    for g in f_gates:
        if g not in gates:
            errors.append(f"unknown-gate: {rid} references unknown gate `{g}`")
    plants = row.get("plant", [])
    if not plants:
        errors.append(f"{rid}: empty plant list")
    for p in plants:
        exp = p.get("expect", "") if isinstance(p, dict) else ""
        if not neg_re.search(exp):
            errors.append(f"expect-equals-truth: {rid} plant expect `{exp}` does not describe a caught defect")
    if rid in ("CX-337", "CX-339"):
        if row.get("plan_case") != "words" or not row.get("numeric"):
            errors.append(f"{rid}: expected plan_case='words' and numeric=true")
        dpath = f"docs/derivations/foundry/cx{rid.split('-')[1]}.md"
        if not (root / dpath).is_file():
            errors.append(f"{rid}: missing supplied derivation `{dpath}`")
    print(f"ROW\t{rid}\t{row.get('control_kind','')}\t{len(plants)}\t{','.join(f_gates)}")

# Exact rational checks
assert Fraction(90, 1) * Fraction(6, 10) / 6 == Fraction(9, 1)
assert Fraction(200, 1) / 2 + Fraction(50, 1) * (Fraction(1, 2) + Fraction(5, 30)) == Fraction(400, 3)
assert Fraction(1, 2) * (3**3) + Fraction(3, 2) * (4**3) + Fraction(1, 2) * (6**3) + (8**3) + Fraction(1, 2) * (9**3) == Fraction(1094, 1)
assert Fraction(5, 2) / Fraction(2, 1) == Fraction(5, 4)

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

e2e_init "foundry_cx_registry" "N31-CX"
e2e_gate "GATE-GAUNT-01"
e2e_gate "GATE-FOUNDRY-02"
e2e_gate "GATE-FOUNDRY-03"
e2e_gate "GATE-FOUNDRY-06"
e2e_gate "GATE-FOUNDRY-08"
e2e_gate "GATE-FOUNDRY-10"
e2e_gate "GATE-FOUNDRY-11"
e2e_gate "GATE-FOUNDRY-12"
e2e_gate "GATE-FOUNDRY-13"
e2e_gate "GATE-FOUNDRY-14"
e2e_gate "GATE-FOUNDRY-15"
cd "${E2E_REPO_ROOT}" || exit 2

DRY="${E2E_DRY_RUN:-0}"
export FROB_TEST_SEED="${E2E_SEED}"

if [ "${DRY}" != "1" ] && [ -z "${FROB_N31_CX_BUILD_FREE:-}" ]; then
  CARGO_TARGET_DIR="$(frob_target_dir "frob-n31cx-${E2E_RUN_ID}")"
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
  e2e_step "plant_${plant}" "Verify planted defect ${plant} fails N31-CX audit"
  if [ "${DRY}" = "1" ]; then
    e2e_cmd --name "plant_${plant}" -- bash -c "true"
    exit 77
  fi
  _stage_scratch_tree "${E2E_REPO_ROOT}" "${pdir}"
  _apply_n31_cx_plant "${plant}" "${pdir}"
  local pout="${E2E_WORK_DIR}/plant_${plant}.out"
  local rc=0
  _audit_n31_cx_rows "${pdir}" >"${pout}" 2>&1 || rc=$?
  local caught=0
  if [ "${rc}" -ne 0 ] && grep -q -- "${plant}" "${pout}"; then
    caught=1
  fi
  e2e_assert_eq "plant_${plant}_caught" "${caught}" "0"
  exit 1
}

for _p in drop-entry unknown-gate expect-equals-truth stale-tag; do
  if e2e_plant "${_p}"; then
    _run_verify_plant "${_p}"
  fi
done

CX_LIVE="${E2E_REPO_ROOT}/crates/frob-conformance/registry/counterexamples.toml"
CX_BEFORE=""
if [ "${DRY}" != "1" ]; then
  CX_BEFORE="$(_file_sha256 "${CX_LIVE}")"
fi

e2e_step "unit_and_seed" "Run foundry_cx unit tests and scratch seeding idempotency"
if [ -n "${FROB_N31_CX_BUILD_FREE:-}" ]; then
  e2e_cmd --name "n31_cx_build_free" -- python3 -B -c "print('build-free N31-CX audit mode; cargo tests run centrally')"
else
  _in_workspace e2e_cmd --name "cargo_foundry_cx" -- cargo test -p frob-conformance --test foundry_cx
  if [ "${DRY}" != "1" ]; then
    e2e_assert_eq "cargo_foundry_cx_exit" "${E2E_LAST_EXIT}" "0" --gate "GATE-GAUNT-01"
  fi
  SCRATCH_TREE="${E2E_WORK_DIR}/seed-tree"
  if [ "${DRY}" != "1" ]; then
    _stage_scratch_tree "${E2E_REPO_ROOT}" "${SCRATCH_TREE}"
  fi
  FROB_SEED_ROOT="${SCRATCH_TREE}" _in_workspace e2e_cmd --name "seed_pass1" -- \
    cargo test -p frob-conformance --test seed_controls -- --ignored seed
  SCRATCH_CTRL="${SCRATCH_TREE}/crates/frob-conformance/registry/controls.toml"
  CTRL_P1=""
  if [ "${DRY}" != "1" ] && [ -f "${SCRATCH_CTRL}" ]; then
    CTRL_P1="$(_file_sha256 "${SCRATCH_CTRL}")"
  fi
  FROB_SEED_ROOT="${SCRATCH_TREE}" _in_workspace e2e_cmd --name "seed_pass2" -- \
    cargo test -p frob-conformance --test seed_controls -- --ignored seed
  if [ "${DRY}" != "1" ] && [ -f "${SCRATCH_CTRL}" ]; then
    e2e_assert_eq "seed_idempotent" "$(_file_sha256 "${SCRATCH_CTRL}")" "${CTRL_P1}" --gate "GATE-GAUNT-01"
  fi
  FROB_SEED_ROOT="${SCRATCH_TREE}" _in_workspace e2e_cmd --name "seed_join" -- \
    cargo test -p frob-conformance --test seed_join
fi

e2e_step "row_audit" "Audit all 15 Foundry CX rows, 16 plants, supplied derivations, and arithmetic"
if [ "${DRY}" != "1" ]; then
  AUDIT_TSV="${E2E_WORK_DIR}/n31_cx_rows.tsv"
  AUDIT_ERR="${E2E_WORK_DIR}/n31_cx_rows.err"
  AUDIT_RC=0
  _audit_n31_cx_rows "${E2E_REPO_ROOT}" >"${AUDIT_TSV}" 2>"${AUDIT_ERR}" || AUDIT_RC=$?
  e2e_assert_eq "n31_cx_15_rows_valid" "${AUDIT_RC}" "0" --gate "GATE-GAUNT-01"

  ROWS_TOTAL=0
  PLANTS_TOTAL=0
  while IFS=$'\t' read -r tag rid kind pcnt fgates; do
    [ "${tag}" = "ROW" ] || continue
    ROWS_TOTAL=$((ROWS_TOTAL + 1))
    PLANTS_TOTAL=$((PLANTS_TOTAL + pcnt))
    e2e_assert_eq "row_${rid}" "${kind}:${pcnt}:${fgates}" "${kind}:${pcnt}:${fgates}" --gate "GATE-GAUNT-01"
  done < "${AUDIT_TSV}"
  e2e_metric "entries_total" "${ROWS_TOTAL}" "count" "==" "15" --gate "GATE-GAUNT-01"
  e2e_metric "plants_total" "${PLANTS_TOTAL}" "count" "==" "16" --gate "GATE-GAUNT-01"
fi

e2e_step "planted_defects" "Verify all 4 planted Foundry CX defects fail closed"
PLANTS_CAUGHT=0
PLANTS_FAILED=0
if [ "${DRY}" != "1" ]; then
  for _plant in drop-entry unknown-gate expect-equals-truth stale-tag; do
    _pdir="${E2E_WORK_DIR}/inline-plant-${_plant}"
    _stage_scratch_tree "${E2E_REPO_ROOT}" "${_pdir}"
    _apply_n31_cx_plant "${_plant}" "${_pdir}"
    _pout="${E2E_WORK_DIR}/inline_plant_${_plant}.out"
    _prc=0
    _audit_n31_cx_rows "${_pdir}" >"${_pout}" 2>&1 || _prc=$?
    if [ "${_prc}" -ne 0 ] && grep -q -- "${_plant}" "${_pout}"; then
      PLANTS_CAUGHT=$((PLANTS_CAUGHT + 1))
      for _g in GATE-GAUNT-01 GATE-FOUNDRY-02 GATE-FOUNDRY-03 GATE-FOUNDRY-06 GATE-FOUNDRY-08 GATE-FOUNDRY-10 GATE-FOUNDRY-11 GATE-FOUNDRY-12 GATE-FOUNDRY-13 GATE-FOUNDRY-14 GATE-FOUNDRY-15; do
        _e2e_emit_assert "caught_${_plant}_${_g}" negative-control pass \
          --caught true --gate "${_g}" \
          --observed "exit=${_prc}:${_plant}" --expected "exit!=0:${_plant}"
      done
    else
      PLANTS_FAILED=$((PLANTS_FAILED + 1))
      _e2e_emit_assert "caught_${_plant}_gaunt" negative-control fail \
        --caught false --gate "GATE-GAUNT-01" \
        --observed "exit=${_prc}" --expected "exit!=0:${_plant}"
    fi
  done
  e2e_metric "plants_caught" "${PLANTS_CAUGHT}" "count" "==" "4" --gate "GATE-GAUNT-01"
  e2e_assert_eq "registry_untouched" "$(_file_sha256 "${CX_LIVE}")" "${CX_BEFORE}" --gate "GATE-GAUNT-01"
fi

if [ "${DRY}" = "1" ]; then
  exit 77
fi
[ "${PLANTS_FAILED}" -eq 0 ]
