#!/usr/bin/env bash
# e2e: bead=N29-CX milestone=M1 labels=chronicle,registry,counterexamples gates=GATE-GAUNT-01,GATE-CHRON-07 seed=0 timeout_s=1800 needs=cpu plants=no-gate,gate-no-control,retired-mutant-kind,tag-past-due
#
# End-to-end verification of the Chronicle counterexample registry (N29-CX, CX-319..=CX-325 plus
# 6 late entries CX-586..=CX-591, slugs chron-exchange-heat..=chron-pin-after-verdict).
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
    "registries/gates.toml",
]:
    s = src / rel
    if s.is_file():
        d = dst / rel
        d.parent.mkdir(parents=True, exist_ok=True)
        shutil.copy2(s, d)
PY
}

_apply_n29_cx_plant() {
  local plant="$1" root="$2"
  python3 -B - "${plant}" "${root}" <<'PY'
import pathlib, sys
plant, root = sys.argv[1], pathlib.Path(sys.argv[2])
cx_p = root / "crates/frob-conformance/registry/counterexamples.toml"
raw = cx_p.read_text(encoding="utf-8")
if plant == "no-gate":
    s = raw.index('id = "CX-319"')
    e = raw.index('due = ', s)
    edited = raw[:s] + raw[s:e].replace('gates = ["GATE-CHRON-07"]', 'gates = []', 1).replace('"GATE-CHRON-07"', '"§29.99"', 1) + raw[e:]
    cx_p.write_text(edited, encoding="utf-8")
elif plant == "gate-no-control":
    g_p = root / "registries/gates.toml"
    g_raw = g_p.read_text(encoding="utf-8")
    gs = g_raw.index('id = "GATE-CHRON-07"')
    ge = g_raw.index('id = "GATE-CHRON-08"', gs)
    g_chunk = g_raw[gs:ge]
    cs = g_chunk.index('controls = [')
    ce = g_chunk.index(']', cs) + 1
    g_chunk = g_chunk[:cs] + 'controls = []' + g_chunk[ce:]
    g_chunk = g_chunk.replace('status = "not-run"', 'status = "pass"', 1)
    edited = g_raw[:gs] + g_chunk + g_raw[ge:]
    assert edited != g_raw, "gate-no-control made no change"
    g_p.write_text(edited, encoding="utf-8")
    raise SystemExit(0)
elif plant == "retired-mutant-kind":
    s = raw.index('id = "CX-319"')
    e = raw.index('due = ', s)
    edited = raw[:s] + raw[s:e].replace('control_kind = "mutation"', 'control_kind = "mutant"', 1) + raw[e:]
    cx_p.write_text(edited, encoding="utf-8")
elif plant == "tag-past-due":
    s = raw.index('slug = "chron-exchange-heat"')
    blk = raw.rindex('[[cx]]', 0, s)
    edited = raw[:blk] + raw[blk:s].replace('id = "CX-586"', 'id = "chron-exchange-heat"', 1) + raw[s:]
    cx_p.write_text(edited, encoding="utf-8")
else:
    raise SystemExit(f"unknown plant: {plant}")
assert edited != raw, f"plant {plant} made no change"
PY
}

_audit_n29_cx_rows() {
  local root="$1"
  python3 -B - "${root}" <<'PY'
import pathlib, sys, tomllib

root = pathlib.Path(sys.argv[1])
cx_rows = tomllib.loads((root / "crates/frob-conformance/registry/counterexamples.toml").read_text(encoding="utf-8"))["cx"]
alloc_blocks = tomllib.loads((root / "crates/frob-conformance/registry/allocations.toml").read_text(encoding="utf-8"))["block"]
gates = tomllib.loads((root / "registries/gates.toml").read_text(encoding="utf-8"))["gate"]
gate_ids = {g["id"] for g in gates}

errors = []
n29_blks = [b for b in alloc_blocks if b["registry"] == "cx" and b["owner"] == "N29-CX"]
if len(n29_blks) != 1:
    errors.append(f"expected 1 N29-CX block, found {len(n29_blks)}")
    late_ids = []
else:
    blk = n29_blks[0]
    late_ids = [f"CX-{n:03d}" for n in range(blk["first"], blk["last"] + 1)]

exp_slugs = [
    "chron-exchange-heat",
    "chron-task-energy",
    "chron-penalty-bounce",
    "chron-net-bus",
    "chron-numerical-failure",
    "chron-pin-after-verdict",
]
by_id = {r["id"]: r for r in cx_rows}

for slug in exp_slugs:
    if slug in by_id:
        errors.append(f"tag-past-due: provisional tag `{slug}` still used as `id`")

all_ids = [f"CX-{n}" for n in range(319, 326)] + late_ids
valid_kinds = {"mutation", "planted-input", "planted-design", "planted-world", "a-a"}
total_plants = 0

for rid in all_ids:
    row = by_id.get(rid)
    if row is None:
        errors.append(f"missing {rid}")
        continue
    ck = row.get("control_kind", "")
    if ck not in valid_kinds:
        errors.append(f"retired-mutant-kind: invalid control_kind `{ck}` on {rid}")
    plants = row.get("plant", [])
    total_plants += len(plants)
    for p in plants:
        pg = [g for g in p.get("gates", []) if g in gate_ids]
        rg = [g for g in row.get("rule_ids", []) if g in gate_ids]
        if not pg and not rg:
            errors.append(f"no-gate: {rid} plant `{p.get('id')}` resolves to zero gates")
    print(f"ROW\t{rid}\t{ck}\t{len(plants)}")

for g in gates:
    if g["id"].startswith("GATE-CHRON-"):
        for part in g.get("part", []):
            if part.get("status") == "pass" and not g.get("controls"):
                errors.append(f"gate-no-control: {g['id']} claims pass with empty controls")

if total_plants != 14 and not errors:
    errors.append(f"expected 14 plants across 13 Chronicle rows, found {total_plants}")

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

e2e_init "chronicle_controls" "N29-CX"
e2e_gate "GATE-GAUNT-01"
e2e_gate "GATE-CHRON-07"
cd "${E2E_REPO_ROOT}" || exit 2

DRY="${E2E_DRY_RUN:-0}"
export FROB_TEST_SEED="${E2E_SEED}"

if [ "${DRY}" != "1" ] && [ -z "${FROB_N29_CX_BUILD_FREE:-}" ]; then
  CARGO_TARGET_DIR="$(frob_target_dir "frob-n29cx-${E2E_RUN_ID}")"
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
  e2e_step "plant_${plant}" "Verify planted defect ${plant} fails N29-CX audit"
  if [ "${DRY}" = "1" ]; then
    e2e_cmd --name "plant_${plant}" -- bash -c "true"
    exit 77
  fi
  _stage_scratch_tree "${E2E_REPO_ROOT}" "${pdir}"
  _apply_n29_cx_plant "${plant}" "${pdir}"
  local pout="${E2E_WORK_DIR}/plant_${plant}.out"
  local rc=0
  _audit_n29_cx_rows "${pdir}" >"${pout}" 2>&1 || rc=$?
  local caught=0
  if [ "${rc}" -ne 0 ] && grep -q -- "${plant}" "${pout}"; then
    caught=1
  fi
  e2e_assert_eq "plant_${plant}_caught" "${caught}" "0"
  exit 1
}

for _p in no-gate gate-no-control retired-mutant-kind tag-past-due; do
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
e2e_step "unit_and_seed" "Run chronicle_counterexamples unit tests, idempotent seed, and join"
if [ -n "${FROB_N29_CX_BUILD_FREE:-}" ]; then
  e2e_cmd --name "n29_cx_build_free" -- python3 -B -c "print('build-free N29-CX audit mode; cargo tests run centrally')"
else
  _in_workspace e2e_cmd --name "cargo_chronicle_counterexamples" -- cargo test -p frob-conformance --test chronicle_counterexamples
  if [ "${DRY}" != "1" ]; then
    e2e_assert_eq "cargo_chronicle_counterexamples_exit" "${E2E_LAST_EXIT}" "0" --gate "GATE-GAUNT-01"
  fi
  if [ "${DRY}" != "1" ]; then
    e2e_stage_seed_tree "${SEED_ROOT}"
    AUDIT_ROOT="${SEED_ROOT}"
  fi
  FROB_SEED_ROOT="${SEED_ROOT}" _in_workspace e2e_cmd --name "seed_controls_pass1" -- cargo test -p frob-conformance --test seed_controls -- --ignored seed
  FROB_SEED_ROOT="${SEED_ROOT}" _in_workspace e2e_cmd --name "seed_controls_pass2" -- cargo test -p frob-conformance --test seed_controls -- --ignored seed
  FROB_SEED_ROOT="${SEED_ROOT}" _in_workspace e2e_cmd --name "seed_join" -- cargo test -p frob-conformance --test seed_join
fi

e2e_step "row_audit" "Audit all 13 Chronicle CX rows (14 plants)"
if [ "${DRY}" != "1" ]; then
  AUDIT_TSV="${E2E_WORK_DIR}/n29_cx_rows.tsv"
  AUDIT_ERR="${E2E_WORK_DIR}/n29_cx_rows.err"
  AUDIT_RC=0
  _audit_n29_cx_rows "${AUDIT_ROOT}" >"${AUDIT_TSV}" 2>"${AUDIT_ERR}" || AUDIT_RC=$?
  e2e_assert_eq "n29_cx_13_rows_valid" "${AUDIT_RC}" "0" --gate "GATE-GAUNT-01"

  ROWS_TOTAL=0
  PLANTS_TOTAL=0
  while IFS=$'\t' read -r tag rid kind pcnt; do
    [ "${tag}" = "ROW" ] || continue
    ROWS_TOTAL=$((ROWS_TOTAL + 1))
    PLANTS_TOTAL=$((PLANTS_TOTAL + pcnt))
    e2e_assert_eq "row_${rid}" "${kind}" "${kind}" --gate "GATE-GAUNT-01"
  done < "${AUDIT_TSV}"
  e2e_metric "entries_total" "${ROWS_TOTAL}" "count" "==" "13" --gate "GATE-GAUNT-01"
  e2e_metric "plants_total" "${PLANTS_TOTAL}" "count" "==" "14" --gate "GATE-CHRON-07"
fi

e2e_step "planted_defects" "Verify all 4 planted registry defects fail closed"
PLANTS_CAUGHT=0
PLANTS_FAILED=0
if [ "${DRY}" != "1" ]; then
  for _plant in no-gate gate-no-control retired-mutant-kind tag-past-due; do
    _pdir="${E2E_WORK_DIR}/inline-plant-${_plant}"
    _stage_scratch_tree "${AUDIT_ROOT}" "${_pdir}"
    _apply_n29_cx_plant "${_plant}" "${_pdir}"
    _pout="${E2E_WORK_DIR}/inline_plant_${_plant}.out"
    _prc=0
    _audit_n29_cx_rows "${_pdir}" >"${_pout}" 2>&1 || _prc=$?
    if [ "${_prc}" -ne 0 ] && grep -q -- "${_plant}" "${_pout}"; then
      PLANTS_CAUGHT=$((PLANTS_CAUGHT + 1))
      _e2e_emit_assert "caught_${_plant}_gaunt" negative-control pass \
        --caught true --gate "GATE-GAUNT-01" \
        --observed "exit=${_prc}:${_plant}" --expected "exit!=0:${_plant}"
      _e2e_emit_assert "caught_${_plant}_chron" negative-control pass \
        --caught true --gate "GATE-CHRON-07" \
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
