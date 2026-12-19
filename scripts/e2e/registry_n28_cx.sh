#!/usr/bin/env bash
# e2e: bead=N28-CX milestone=M1 labels=atelier,registry gates=GATE-GAUNT-01,GATE-ATEL-02 seed=0 timeout_s=1800 needs=cpu plants=no-plant,unknown-gate,digit-changed,shared-equivalent,stale-tag
#
# End-to-end verification of the Atelier counterexample registry (N28-CX, CX-302..=CX-318 plus
# 2 late entries CX-599..=CX-600, slugs CX-28L-1 and CX-28L-2).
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
    "crates/frob-conformance/registry/known_answers.toml",
    "crates/frob-conformance/registry/rule_gates.toml",
    "crates/frob-conformance/registry/seed_map.toml",
    "crates/frob-conformance/registry/seed_findings.toml",
    "crates/frob-conformance/registry/relations.toml",
    "crates/frob-conformance/registry/pilots.toml",
    "crates/frob-conformance/registry/coverage_plan_time.toml",
    "crates/frob-conformance/registry/bets.toml",
    "crates/frob-conformance/registry/constructions.toml",
    "crates/frob-conformance/registry/obligations.toml",
    "crates/frob-conformance/registry/risks.toml",
    "crates/frob-conformance/registry/certifiers.toml",
    "crates/frob-conformance/registry/safety.toml",
    "registries/gates.toml",
    "registries/decisions.toml",
    "registries/refusals.toml",
    "registries/invariants.toml",
]:
    s = src / rel
    if s.is_file():
        d = dst / rel
        d.parent.mkdir(parents=True, exist_ok=True)
        shutil.copy2(s, d)
for dir_rel in ["docs/pilots", "receipts/pilots"]:
    sdir = src / dir_rel
    if sdir.is_dir():
        ddir = dst / dir_rel
        ddir.mkdir(parents=True, exist_ok=True)
        for f in sorted(sdir.iterdir()):
            if f.is_file():
                shutil.copy2(f, ddir / f.name)
PY
}

_apply_n28_cx_plant() {
  local plant="$1" root="$2"
  python3 -B - "${plant}" "${root}" <<'PY'
import pathlib, sys
plant, root = sys.argv[1], pathlib.Path(sys.argv[2])
cx_p = root / "crates/frob-conformance/registry/counterexamples.toml"
raw = cx_p.read_text(encoding="utf-8")
if plant == "no-plant":
    s = raw.index('id = "CX-302"')
    ps = raw.index('plant = [', s)
    pe = raw.index('\n]', ps) + 2
    edited = raw[:ps] + 'plant = []' + raw[pe:]
elif plant == "unknown-gate":
    s = raw.index('id = "CX-302"')
    nxt = raw.index('[[cx]]', s + 1)
    edited = raw[:s] + raw[s:nxt].replace("GATE-ATEL-02", "GATE-ATEL-99") + raw[nxt:]
elif plant == "digit-changed":
    s = raw.index('id = "CX-306"')
    nxt = raw.index('[[cx]]', s + 1)
    edited = raw[:s] + raw[s:nxt].replace("0.94176", "0.94167") + raw[nxt:]
elif plant == "shared-equivalent":
    s = raw.index('id = "CX-306"')
    nxt = raw.index('[[cx]]', s + 1)
    edited = raw[:s] + raw[s:nxt].replace('same_as = "CX-076"', 'same_as = ""', 1) + raw[nxt:]
elif plant == "stale-tag":
    s = raw.index('slug = "CX-28L-1"')
    blk = raw.rindex('[[cx]]', 0, s)
    edited = raw[:blk] + raw[blk:s].replace('id = "CX-599"', 'id = "CX-28L-1"', 1) + raw[s:]
else:
    raise SystemExit(f"unknown plant: {plant}")
assert edited != raw, f"plant {plant} made no change"
cx_p.write_text(edited, encoding="utf-8")
PY
}

_audit_n28_cx_rows() {
  local root="$1"
  python3 -B - "${root}" <<'PY'
from fractions import Fraction
import json, pathlib, sys, tomllib

root = pathlib.Path(sys.argv[1])
cx_rows = tomllib.loads((root / "crates/frob-conformance/registry/counterexamples.toml").read_text(encoding="utf-8"))["cx"]
alloc_blocks = tomllib.loads((root / "crates/frob-conformance/registry/allocations.toml").read_text(encoding="utf-8"))["block"]
gates = tomllib.loads((root / "registries/gates.toml").read_text(encoding="utf-8"))["gate"]
gate_ids = {g["id"] for g in gates}

errors = []
n28_blks = [b for b in alloc_blocks if b["registry"] == "cx" and b["owner"] == "N28-CX"]
if len(n28_blks) != 1:
    errors.append(f"missing N28-CX block (found {len(n28_blks)})")
    late_ids = []
else:
    blk = n28_blks[0]
    late_ids = [f"CX-{n:03d}" for n in range(blk["first"], blk["last"] + 1)]
    if blk.get("tags") != ["CX-28L-1", "CX-28L-2"] or blk.get("count") != 2:
        errors.append("N28-CX allocation block tags/count mismatch")

for r in cx_rows:
    if r.get("id") in ("CX-28L-1", "CX-28L-2"):
        errors.append(f"stale-tag: provisional tag `{r['id']}` left as id at M1")

by_id = {r["id"]: r for r in cx_rows if r.get("id")}
all_ids = [f"CX-{n}" for n in range(302, 319)] + late_ids
equivs = {"CX-306": "CX-076", "CX-307": "CX-052", "CX-308": "CX-262", "CX-314": "CX-282"}
facts = {"CX-302", "CX-314", "CX-318"}

obligations = 0
for rid in all_ids:
    row = by_id.get(rid)
    if row is None:
        errors.append(f"missing Atelier row {rid}")
        continue
    plants = row.get("plant", [])
    if not plants:
        errors.append(f"no-plant: {rid} has empty plant list")
        continue
    for g in row.get("rule_ids", []):
        if (g.startswith("GATE-") or g.startswith("INT-") or g.startswith("KILL-")) and g not in gate_ids:
            errors.append(f"unknown-gate: {rid} references unknown gate `{g}`")
    for p in plants:
        for g in p.get("gates", []):
            if g not in gate_ids:
                errors.append(f"unknown-gate: {rid} plant `{p.get('id')}` references unknown gate `{g}`")
    if rid in equivs and row.get("same_as") != equivs[rid]:
        errors.append(f"shared-equivalent: {rid} expected same_as={equivs[rid]}, got `{row.get('same_as', '')}`")
    is_obl = (rid in facts and row.get("rerun") is False) or (not row.get("numeric", True))
    if is_obl:
        obligations += 1
    if rid in facts and row.get("rerun") is not False:
        errors.append(f"FACT row {rid} expected rerun=false")
    print(f"ROW\t{rid}\t{row.get('control_kind','')}\t{len(plants)}\t{'obligation' if is_obl else 'pending'}")

# Exact energy arithmetic check (digit-changed plant: 0.94176 -> 0.94167)
exact_j = Fraction(8, 1) * Fraction(981, 100) * Fraction(12, 1000)
assert exact_j == Fraction(94176, 100000)
cx306 = by_id.get("CX-306")
if cx306 is not None and "0.94176" not in cx306.get("case", ""):
    errors.append("digit-changed: CX-306 case missing exact energy value 0.94176 J")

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

e2e_init "registry_n28_cx" "N28-CX"
e2e_gate "GATE-GAUNT-01"
e2e_gate "GATE-ATEL-02"
cd "${E2E_REPO_ROOT}" || exit 2

DRY="${E2E_DRY_RUN:-0}"
export FROB_TEST_SEED="${E2E_SEED}"

if [ "${DRY}" != "1" ] && [ -z "${FROB_N28_CX_BUILD_FREE:-}" ]; then
  CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$(frob_target_dir "frob-n28cx-${E2E_RUN_ID}")}"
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
  e2e_step "plant_${plant}" "Verify planted defect ${plant} fails N28-CX audit"
  if [ "${DRY}" = "1" ]; then
    e2e_cmd --name "plant_${plant}" -- bash -c "true"
    exit 77
  fi
  _stage_scratch_tree "${E2E_REPO_ROOT}" "${pdir}"
  _apply_n28_cx_plant "${plant}" "${pdir}"
  local pout="${E2E_WORK_DIR}/plant_${plant}.out"
  local rc=0
  _audit_n28_cx_rows "${pdir}" >"${pout}" 2>&1 || rc=$?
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

for _p in no-plant unknown-gate digit-changed shared-equivalent stale-tag; do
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

e2e_step "unit_and_seed" "Run cx_atelier unit tests, scratch idempotent seed, join, and controls report"
if [ -n "${FROB_N28_CX_BUILD_FREE:-}" ]; then
  e2e_cmd --name "n28_cx_build_free" -- python3 -B -c "print('build-free N28-CX audit mode; cargo tests run centrally')"
else
  SCRATCH_TREE="${E2E_WORK_DIR}/seed_scratch"
  if [ "${DRY}" != "1" ]; then
    _stage_scratch_tree "${E2E_REPO_ROOT}" "${SCRATCH_TREE}"
  fi
  _in_workspace e2e_cmd --name "cargo_cx_atelier" -- cargo test -p frob-conformance --test cx_atelier
  if [ "${DRY}" != "1" ]; then
    e2e_assert_eq "cargo_cx_atelier_exit" "${E2E_LAST_EXIT}" "0" --gate "GATE-GAUNT-01"
  fi
  FROB_SEED_ROOT="${SCRATCH_TREE}" _in_workspace e2e_cmd --name "seed_controls_pass1" -- \
    cargo test -p frob-conformance --test seed_controls -- --ignored seed
  SCRATCH_CTRL="${SCRATCH_TREE}/crates/frob-conformance/registry/controls.toml"
  CTRL_AFTER_P1=""
  if [ "${DRY}" != "1" ]; then
    e2e_assert_eq "seed_controls_pass1_exit" "${E2E_LAST_EXIT}" "0" --gate "GATE-GAUNT-01"
    CTRL_AFTER_P1="$(_file_sha256 "${SCRATCH_CTRL}")"
  fi
  FROB_SEED_ROOT="${SCRATCH_TREE}" _in_workspace e2e_cmd --name "seed_controls_pass2" -- \
    cargo test -p frob-conformance --test seed_controls -- --ignored seed
  if [ "${DRY}" != "1" ]; then
    e2e_assert_eq "seed_controls_pass2_exit" "${E2E_LAST_EXIT}" "0" --gate "GATE-GAUNT-01"
    e2e_assert_eq "controls_idempotent_second_seed" "$(_file_sha256 "${SCRATCH_CTRL}")" "${CTRL_AFTER_P1}" --gate "GATE-GAUNT-01"
  fi
  FROB_SEED_ROOT="${SCRATCH_TREE}" _in_workspace e2e_cmd --name "seed_join" -- \
    cargo test -p frob-conformance --test seed_join
  if [ "${DRY}" != "1" ]; then
    e2e_assert_eq "seed_join_exit" "${E2E_LAST_EXIT}" "0" --gate "GATE-GAUNT-01"
  fi
  _in_workspace e2e_cmd --name "registry_report_ch28" -- \
    cargo run -p frob-conformance --example registry_report -- controls --chapter 28 --repo-root "${SCRATCH_TREE}" --json
  if [ "${DRY}" != "1" ]; then
    e2e_assert_eq "registry_report_ch28_exit" "${E2E_LAST_EXIT}" "0" --gate "GATE-GAUNT-01"
  fi
fi

e2e_step "row_audit" "Audit all 19 Atelier CX rows, equivalents, arithmetic, and obligations"
if [ "${DRY}" != "1" ]; then
  AUDIT_TSV="${E2E_WORK_DIR}/n28_cx_rows.tsv"
  AUDIT_ERR="${E2E_WORK_DIR}/n28_cx_rows.err"
  AUDIT_RC=0
  _audit_n28_cx_rows "${E2E_REPO_ROOT}" >"${AUDIT_TSV}" 2>"${AUDIT_ERR}" || AUDIT_RC=$?
  e2e_assert_eq "n28_cx_19_rows_valid" "${AUDIT_RC}" "0" --gate "GATE-GAUNT-01"

  ROWS_TOTAL=0
  CONTROLS_TOTAL=0
  OBLIGATIONS_TOTAL=0
  PENDING_TOTAL=0
  while IFS=$'\t' read -r tag rid kind pcnt state; do
    [ "${tag}" = "ROW" ] || continue
    ROWS_TOTAL=$((ROWS_TOTAL + 1))
    CONTROLS_TOTAL=$((CONTROLS_TOTAL + pcnt))
    if [ "${state}" = "obligation" ]; then
      OBLIGATIONS_TOTAL=$((OBLIGATIONS_TOTAL + 1))
    else
      PENDING_TOTAL=$((PENDING_TOTAL + 1))
    fi
    e2e_assert_eq "row_${rid}" "${pcnt}" "1" --gate "GATE-GAUNT-01"
  done < "${AUDIT_TSV}"
  e2e_metric "entries_total" "${ROWS_TOTAL}" "count" "==" "19" --gate "GATE-GAUNT-01"
  e2e_metric "controls_total" "${CONTROLS_TOTAL}" "count" "==" "19" --gate "GATE-ATEL-02"
  e2e_metric "obligations_total" "${OBLIGATIONS_TOTAL}" "count" "==" "4" --gate "GATE-GAUNT-01"
  e2e_metric "pending_total" "${PENDING_TOTAL}" "count" "==" "15" --gate "GATE-GAUNT-01"
fi

e2e_step "planted_defects" "Verify all 5 planted Atelier catalogue defects fail closed"
PLANTS_CAUGHT=0
PLANTS_FAILED=0
if [ "${DRY}" != "1" ]; then
  for _plant in no-plant unknown-gate digit-changed shared-equivalent stale-tag; do
    _pdir="${E2E_WORK_DIR}/inline-plant-${_plant}"
    _stage_scratch_tree "${E2E_REPO_ROOT}" "${_pdir}"
    _apply_n28_cx_plant "${_plant}" "${_pdir}"
    _pout="${E2E_WORK_DIR}/inline_plant_${_plant}.out"
    _prc=0
    _audit_n28_cx_rows "${_pdir}" >"${_pout}" 2>&1 || _prc=$?
    if [ "${_prc}" -ne 0 ] && grep -q -- "${_plant}" "${_pout}"; then
      PLANTS_CAUGHT=$((PLANTS_CAUGHT + 1))
      _e2e_emit_assert "caught_${_plant}_gaunt" negative-control pass \
        --caught true --gate "GATE-GAUNT-01" \
        --observed "exit=${_prc}:${_plant}" --expected "exit!=0:${_plant}"
      _e2e_emit_assert "caught_${_plant}_atel" negative-control pass \
        --caught true --gate "GATE-ATEL-02" \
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
