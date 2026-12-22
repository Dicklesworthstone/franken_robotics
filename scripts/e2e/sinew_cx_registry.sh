#!/usr/bin/env bash
# e2e: bead=N15-CX milestone=M1 labels=sinew,registry,counterexamples gates=GATE-GAUNT-01,GATE-SINEW-08 seed=0 timeout_s=1800 needs=cpu plants=deleted-entry,empty-plant,late-tag-past-due,boundary-not-control
#
# End-to-end verification of the Sinew counterexample registry (N15-CX, CX-135..=CX-143 plus
# 4 late entries CX-595..=CX-598, slugs coupled-torque-box..=linkage-constant-ratio).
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

_apply_n15_cx_plant() {
  local plant="$1" root="$2"
  python3 -B - "${plant}" "${root}" <<'PY'
import pathlib, sys
plant, root = sys.argv[1], pathlib.Path(sys.argv[2])
cx_p = root / "crates/frob-conformance/registry/counterexamples.toml"
raw = cx_p.read_text(encoding="utf-8")
if plant == "deleted-entry":
    s = raw.index('[[cx]]\nid = "CX-143"')
    nxt = raw.find('\n[[cx]]\n', s + 1)
    edited = raw[:s] + (raw[nxt + 1:] if nxt != -1 else "")
    cx_p.write_text(edited, encoding="utf-8")
elif plant == "empty-plant":
    s = raw.index('id = "CX-135"')
    ps = raw.index('plant = [', s)
    pe = raw.index('\n]', ps) + 2
    edited = raw[:ps] + 'plant = []' + raw[pe:]
    cx_p.write_text(edited, encoding="utf-8")
elif plant == "late-tag-past-due":
    s = raw.index('slug = "coupled-torque-box"')
    blk = raw.rindex('[[cx]]', 0, s)
    edited = raw[:blk] + raw[blk:s].replace('id = "CX-595"', 'id = "CX-SINEW-a"', 1) + raw[s:]
    cx_p.write_text(edited, encoding="utf-8")
elif plant == "boundary-not-control":
    s = raw.index('id = "CX-135"')
    es = raw.index('expect = "', s)
    ee = raw.index('"', es + len('expect = "')) + 1
    edited = raw[:es] + 'expect = "the request is refused at the limit"' + raw[ee:]
    cx_p.write_text(edited, encoding="utf-8")
else:
    raise SystemExit(f"unknown plant: {plant}")
assert edited != raw, f"plant {plant} made no change"
PY
}

_audit_n15_cx_rows() {
  local root="$1"
  local repo_root="${2:-${E2E_REPO_ROOT:-$(cd "${SCRIPT_DIR}/../.." && pwd -P)}}"
  local lib_dir="${repo_root}/scripts/lib"
  python3 -B - "${root}" "${lib_dir}" "${repo_root}" <<'PY'
import json, pathlib, sys, tomllib

root = pathlib.Path(sys.argv[1])
sys.path.insert(0, sys.argv[2])
import planted_catalog as pc

catalog_index = pc.PlantedCatalogIndex.for_roots(root, pathlib.Path(sys.argv[3]))
cx_rows = tomllib.loads((root / "crates/frob-conformance/registry/counterexamples.toml").read_text(encoding="utf-8"))["cx"]
alloc_blocks = tomllib.loads((root / "crates/frob-conformance/registry/allocations.toml").read_text(encoding="utf-8"))["block"]
gates = tomllib.loads((root / "registries/gates.toml").read_text(encoding="utf-8"))["gate"]
gate_ids = {g["id"] for g in gates}
controls_path = root / "crates/frob-conformance/registry/controls.toml"
controls = tomllib.loads(controls_path.read_text(encoding="utf-8")).get("control", []) if controls_path.is_file() else []
controls_by_seed = {}
for c in controls:
    controls_by_seed.setdefault(c["seed"], []).append(c)

hist_path = root / "crates/frob-conformance/registry/control_history.ndjson"
caught_seeds = set()
if hist_path.is_file():
    for line in hist_path.read_text(encoding="utf-8").splitlines():
        line = line.strip()
        if not line:
            continue
        rec = json.loads(line)
        if rec.get("outcome") == "caught":
            caught_seeds.add(rec.get("id", ""))

errors = []
n15_blks = [b for b in alloc_blocks if b["registry"] == "cx" and b["owner"] == "N15-CX"]
if len(n15_blks) != 1:
    errors.append(f"missing N15-CX block (found {len(n15_blks)})")
    late_ids = []
else:
    blk = n15_blks[0]
    late_ids = [f"CX-{n:03d}" for n in range(blk["first"], blk["last"] + 1)]

for r in cx_rows:
    rid = r.get("id", "")
    if rid.startswith("CX-SINEW-"):
        errors.append(f"late-tag-past-due: provisional tag `{rid}` still used as id")

by_id = {r["id"]: r for r in cx_rows if r.get("id")}
all_ids = [f"CX-{n}" for n in range(135, 144)] + late_ids
cues = ("accepted where", "admitted where", "fails to refuse", "fails to reject", "not refused", "bypasses", "without refusal", "instead of", "fails:", "must fail", "failed", "got accept")
direct_boundary = ("refused at the limit", "refused or sub-cycled", "witness is rejected", "refuses localization", "request is refused")

total_plants = 0
for rid in all_ids:
    row = by_id.get(rid)
    if row is None:
        errors.append(f"deleted-entry: missing {rid}")
        continue
    plants = row.get("plant", [])
    if not plants:
        errors.append(f"empty-plant: {rid} has empty plant list")
        continue
    total_plants += len(plants)
    for p in plants:
        pg = [g for g in p.get("gates", []) if g in gate_ids]
        rg = [g for g in row.get("rule_ids", []) if g in gate_ids]
        if not pg and not rg:
            errors.append(f"no-gate: {rid} plant `{p.get('id')}` resolves to zero gates")
        exp = p.get("expect", "").strip()
        lo = exp.lower()
        if not p.get("removed_check") and (
            ("FROB-REF-" in exp and not any(c in lo for c in cues))
            or (any(d in lo for d in direct_boundary) and not any(c in lo for c in cues))
        ):
            errors.append(f"boundary-not-control: {rid} plant `{p.get('id')}` restates boundary refusal")
    catalogue_obligation = row.get("label", "").startswith("FACT ") and row.get("rerun") is False
    for ctrl in controls_by_seed.get(rid, []):
        ok, actual_state, expected_state = catalog_index.check_control_state(
            ctrl, catalogue_obligation=catalogue_obligation
        )
        if not ok:
            errors.append(
                f"controls.toml: {rid} {ctrl['id']} unexpected {actual_state} (expected {expected_state})"
            )
    state = "obligation" if catalogue_obligation else "runnable"
    last_out = "caught" if rid in caught_seeds else "never_run"
    print(f"ROW\t{rid}\t{row.get('control_kind','')}\t{len(plants)}\t{state}\t{last_out}")

if total_plants != 15 and not errors:
    errors.append(f"expected 15 Sinew plants across 13 entries, found {total_plants}")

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

e2e_init "sinew_cx_registry" "N15-CX"
e2e_gate "GATE-GAUNT-01"
e2e_gate "GATE-SINEW-08"
cd "${E2E_REPO_ROOT}" || exit 2

DRY="${E2E_DRY_RUN:-0}"
export FROB_TEST_SEED="${E2E_SEED}"

if [ "${DRY}" != "1" ] && [ -z "${FROB_N15_CX_BUILD_FREE:-}" ]; then
  CARGO_TARGET_DIR="$(frob_target_dir "frob-n15cx-${E2E_RUN_ID}")"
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
  e2e_step "plant_${plant}" "Verify planted defect ${plant} fails N15-CX audit"
  if [ "${DRY}" = "1" ]; then
    e2e_cmd --name "plant_${plant}" -- bash -c "true"
    exit 77
  fi
  _stage_scratch_tree "${E2E_REPO_ROOT}" "${pdir}"
  _apply_n15_cx_plant "${plant}" "${pdir}"
  local pout="${E2E_WORK_DIR}/plant_${plant}.out"
  local rc=0
  _audit_n15_cx_rows "${pdir}" >"${pout}" 2>&1 || rc=$?
  local caught=0
  if [ "${rc}" -ne 0 ] && grep -q -- "${plant}" "${pout}"; then
    caught=1
  fi
  e2e_assert_eq "plant_${plant}_caught" "${caught}" "0"
  exit 1
}

for _p in deleted-entry empty-plant late-tag-past-due boundary-not-control; do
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
e2e_step "unit_and_seed" "Run g0_laws Sinew CX tests, idempotent seed, and join"
if [ -n "${FROB_N15_CX_BUILD_FREE:-}" ]; then
  e2e_cmd --name "n15_cx_build_free" -- python3 -B -c "print('build-free N15-CX audit mode; cargo tests run centrally')"
else
  _in_workspace e2e_cmd --name "cargo_g0_sinew_cx" -- cargo test -p frob-conformance --test g0_laws -- registry::sinew_cx
  if [ "${DRY}" != "1" ]; then
    e2e_assert_eq "cargo_g0_sinew_cx_exit" "${E2E_LAST_EXIT}" "0" --gate "GATE-GAUNT-01"
  fi
  if [ "${DRY}" != "1" ]; then
    e2e_stage_seed_tree "${SEED_ROOT}"
    AUDIT_ROOT="${SEED_ROOT}"
  fi
  FROB_SEED_ROOT="${SEED_ROOT}" _in_workspace e2e_cmd --name "seed_controls_pass1" -- cargo test -p frob-conformance --test seed_controls -- --ignored seed
  if [ "${DRY}" != "1" ]; then
    CTRL_AFTER_P1="$(_file_sha256 "${SEED_ROOT}/crates/frob-conformance/registry/controls.toml")"
  fi
  FROB_SEED_ROOT="${SEED_ROOT}" _in_workspace e2e_cmd --name "seed_controls_pass2" -- cargo test -p frob-conformance --test seed_controls -- --ignored seed
  if [ "${DRY}" != "1" ]; then
    e2e_assert_eq "controls_idempotent_second_seed" "$(_file_sha256 "${SEED_ROOT}/crates/frob-conformance/registry/controls.toml")" "${CTRL_AFTER_P1}" --gate "GATE-GAUNT-01"
  fi
  FROB_SEED_ROOT="${SEED_ROOT}" _in_workspace e2e_cmd --name "seed_join" -- cargo test -p frob-conformance --test seed_join
fi

e2e_step "row_audit" "Audit all 13 Sinew CX rows (15 controls) and history"
if [ "${DRY}" != "1" ]; then
  AUDIT_TSV="${E2E_WORK_DIR}/n15_cx_rows.tsv"
  AUDIT_ERR="${E2E_WORK_DIR}/n15_cx_rows.err"
  AUDIT_RC=0
  _audit_n15_cx_rows "${AUDIT_ROOT}" >"${AUDIT_TSV}" 2>"${AUDIT_ERR}" || AUDIT_RC=$?
  e2e_assert_eq "n15_cx_13_rows_valid" "${AUDIT_RC}" "0" --gate "GATE-GAUNT-01"

  ROWS_TOTAL=0
  PLANTS_TOTAL=0
  OBLIGATIONS=0
  NEVER_RUN=0
  while IFS=$'\t' read -r tag rid kind pcnt state last_out; do
    [ "${tag}" = "ROW" ] || continue
    ROWS_TOTAL=$((ROWS_TOTAL + 1))
    PLANTS_TOTAL=$((PLANTS_TOTAL + pcnt))
    if [ "${state}" = "obligation" ]; then
      OBLIGATIONS=$((OBLIGATIONS + pcnt))
    fi
    if [ "${last_out}" = "never_run" ]; then
      NEVER_RUN=$((NEVER_RUN + pcnt))
    fi
    e2e_assert_eq "row_${rid}" "${kind}" "mutation" --gate "GATE-GAUNT-01"
  done < "${AUDIT_TSV}"
  e2e_metric "entries_total" "${ROWS_TOTAL}" "count" "==" "13" --gate "GATE-GAUNT-01"
  e2e_metric "controls_total" "${PLANTS_TOTAL}" "count" "==" "15" --gate "GATE-SINEW-08"
  e2e_metric "controls_obligation" "${OBLIGATIONS}" "count" "==" "1" --gate "GATE-GAUNT-01"
  e2e_metric "controls_never_seen_to_fail" "${NEVER_RUN}" "count" ">=" "0" --gate "GATE-GAUNT-01"
fi

e2e_step "planted_defects" "Verify all 4 planted Sinew catalogue defects fail closed"
PLANTS_CAUGHT=0
PLANTS_FAILED=0
if [ "${DRY}" != "1" ]; then
  for _plant in deleted-entry empty-plant late-tag-past-due boundary-not-control; do
    _pdir="${E2E_WORK_DIR}/inline-plant-${_plant}"
    _stage_scratch_tree "${AUDIT_ROOT}" "${_pdir}"
    _apply_n15_cx_plant "${_plant}" "${_pdir}"
    _pout="${E2E_WORK_DIR}/inline_plant_${_plant}.out"
    _prc=0
    _audit_n15_cx_rows "${_pdir}" >"${_pout}" 2>&1 || _prc=$?
    if [ "${_prc}" -ne 0 ] && grep -q -- "${_plant}" "${_pout}"; then
      PLANTS_CAUGHT=$((PLANTS_CAUGHT + 1))
      _e2e_emit_assert "caught_${_plant}_gaunt" negative-control pass \
        --caught true --gate "GATE-GAUNT-01" \
        --observed "exit=${_prc}:${_plant}" --expected "exit!=0:${_plant}"
      _e2e_emit_assert "caught_${_plant}_sinew" negative-control pass \
        --caught true --gate "GATE-SINEW-08" \
        --observed "exit=${_prc}:${_plant}" --expected "exit!=0:${_plant}"
    else
      PLANTS_FAILED=$((PLANTS_FAILED + 1))
      _e2e_emit_assert "caught_${_plant}_gaunt" negative-control fail \
        --caught false --gate "GATE-GAUNT-01" \
        --observed "exit=${_prc}" --expected "exit!=0:${_plant}"
    fi
  done
  e2e_metric "plants_caught" "${PLANTS_CAUGHT}" "count" "==" "4" --gate "GATE-GAUNT-01"
  e2e_assert_eq "registry_untouched" "$(_file_sha256 "${CX_LIVE}")" "${CX_BEFORE}" --gate "GATE-GAUNT-01"
  e2e_assert_eq "controls_untouched" "$(_file_sha256 "${CTRL_LIVE}")" "${CTRL_BEFORE}" --gate "GATE-GAUNT-01"
fi

if [ "${DRY}" = "1" ]; then
  exit 77
fi
# A failed assertion already fails the run through the harness summary (_e2e_finish).
[ "${PLANTS_FAILED}" -eq 0 ]
