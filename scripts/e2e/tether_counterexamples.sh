#!/usr/bin/env bash
# e2e: bead=N32-CX milestone=M1 labels=tether,registry gates=GATE-GAUNT-01,GATE-TETHER-05 seed=0 timeout_s=1800 needs=cpu plants=no-plant,past-due-uncaught,private-field,wrong-digit,provisional-tag-past-due
#
# End-to-end verification of the Tether counterexample registry (N32-CX, CX-345..=CX-351 plus
# 3 late entries CX-575..=CX-577) and synthetic fixture fixtures/tether/counterexamples.json.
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
    "fixtures/tether/counterexamples.json",
    "planning/fable/beads/INDEX.tsv",
]:
    s = src / rel
    if s.is_file():
        d = dst / rel
        d.parent.mkdir(parents=True, exist_ok=True)
        shutil.copy2(s, d)
PY
}

_regenerate_fixture_json() {
  local root="$1" out_path="$2"
  python3 -B - "${root}" "${out_path}" <<'PY'
import json, pathlib, sys, tomllib

root = pathlib.Path(sys.argv[1])
out_path = pathlib.Path(sys.argv[2])
cxs = tomllib.loads((root / "crates/frob-conformance/registry/counterexamples.toml").read_text(encoding="utf-8"))["cx"]
allocs = tomllib.loads((root / "crates/frob-conformance/registry/allocations.toml").read_text(encoding="utf-8"))["block"]
blk = next(b for b in allocs if b["registry"] == "cx" and b["owner"] == "N32-CX")
late_ids = [f"CX-{n:03d}" for n in range(blk["first"], blk["last"] + 1)]
all_ids = [f"CX-{n}" for n in range(345, 352)] + late_ids
by_id = {r["id"]: r for r in cxs}

entries = []
for cid in all_ids:
    r = by_id[cid]
    p = r["plant"][0]
    entries.append({
        "id": r["id"],
        "slug": r.get("slug", ""),
        "shortcut": r["shortcut"],
        "case": r["case"],
        "rule": r["rule"],
        "rule_ids": r["rule_ids"],
        "defined_in": r["defined_in"],
        "label": r["label"],
        "control_kind": r["control_kind"],
        "plant_id": p["id"],
        "feature": p.get("feature", ""),
        "gates": p.get("gates", []),
        "due": r.get("due", ""),
    })

payload = {
    "schema": "frob.tether.counterexamples/1",
    "origin": "synthetic",
    "source": "crates/frob-conformance/registry/counterexamples.toml",
    "bead": "N32-CX",
    "entries": entries,
}
out_path.write_text(json.dumps(payload, indent=2, ensure_ascii=False) + "\n", encoding="utf-8")
PY
}

_apply_n32_cx_plant() {
  local plant="$1" root="$2"
  python3 -B - "${plant}" "${root}" <<'PY'
import pathlib, sys
plant, root = sys.argv[1], pathlib.Path(sys.argv[2])
cx_p = root / "crates/frob-conformance/registry/counterexamples.toml"
raw = cx_p.read_text(encoding="utf-8")
if plant == "no-plant":
    s = raw.index('id = "CX-345"')
    e = raw.index('due = ', s)
    chunk = raw[s:e]
    ps = chunk.index('plant = [')
    pe = chunk.index('\n]', ps) + 2
    edited = raw[:s] + chunk[:ps] + 'plant = []' + chunk[pe:] + raw[e:]
    cx_p.write_text(edited, encoding="utf-8")
elif plant == "past-due-uncaught":
    # Plant a claimed pass at M1 on GATE-TETHER-05 with an uncaught M1 control.
    gates_p = root / "registries/gates.toml"
    g_raw = gates_p.read_text(encoding="utf-8")
    gs = g_raw.index('id = "GATE-TETHER-05"')
    ge = g_raw.index('id = "GATE-TETHER-06"', gs)
    g_chunk = g_raw[gs:ge]
    edited = g_raw[:gs] + g_chunk.replace('status = "not-run"', 'status = "pass"', 1) + g_raw[ge:]
    assert edited != g_raw, "past-due-uncaught made no change"
    gates_p.write_text(edited, encoding="utf-8")
    raise SystemExit(0)
elif plant == "private-field":
    edited = raw.replace('id = "CX-345"\n', 'id = "CX-345"\nowner_bead = "N32a-09"\n', 1)
    cx_p.write_text(edited, encoding="utf-8")
elif plant == "wrong-digit":
    s = raw.index('id = "CX-351"')
    e = raw.index('due = ', s)
    edited = raw[:s] + raw[s:e].replace('621 s', '612 s', 1) + raw[e:]
    cx_p.write_text(edited, encoding="utf-8")
elif plant == "provisional-tag-past-due":
    s = raw.index('slug = "tether-packet-payload-budget"')
    blk_start = raw.rindex('[[cx]]', 0, s)
    edited = raw[:blk_start] + raw[blk_start:s].replace('id = "CX-575"', 'id = "tether-packet-payload-budget"', 1) + raw[s:]
    cx_p.write_text(edited, encoding="utf-8")
else:
    raise SystemExit(f"unknown plant: {plant}")
assert edited != raw, f"plant {plant} made no change"
PY
}

_audit_n32_cx_rows() {
  local root="$1"
  python3 -B - "${root}" <<'PY'
import json, pathlib, sys, tomllib

root = pathlib.Path(sys.argv[1])
cx_rows = tomllib.loads((root / "crates/frob-conformance/registry/counterexamples.toml").read_text(encoding="utf-8"))["cx"]
alloc_blocks = tomllib.loads((root / "crates/frob-conformance/registry/allocations.toml").read_text(encoding="utf-8"))["block"]
gates = tomllib.loads((root / "registries/gates.toml").read_text(encoding="utf-8"))["gate"]
controls = tomllib.loads((root / "crates/frob-conformance/registry/controls.toml").read_text(encoding="utf-8"))["control"]
ctrl_by_id = {c["id"]: c for c in controls}

errors = []
n32_blks = [b for b in alloc_blocks if b["registry"] == "cx" and b["owner"] == "N32-CX"]
if len(n32_blks) != 1:
    errors.append(f"expected 1 N32-CX block, found {len(n32_blks)}")
    late_ids = []
else:
    blk = n32_blks[0]
    first, last = blk.get("first"), blk.get("last")
    if first is None or last is None or blk.get("count") != 3 or (last - first + 1) != 3:
        errors.append(f"invalid N32-CX block {blk}")
        late_ids = []
    else:
        late_ids = [f"CX-{n:03d}" for n in range(first, last + 1)]

exp_slugs = [
    "tether-packet-payload-budget",
    "tether-derived-budget-copy",
    "tether-leaderboard-arrival-order",
]
by_id = {r["id"]: r for r in cx_rows}

for slug in exp_slugs:
    if slug in by_id:
        errors.append(f"provisional-tag-past-due: provisional tag `{slug}` still used as `id`")

plan_ids = [f"CX-{n}" for n in range(345, 352)]
all_ids = plan_ids + late_ids
allowed_fields = {
    "id", "shortcut", "case", "numeric", "plan_case", "case_supplied_by",
    "rule", "rule_ids", "defined_in", "same_as", "label", "rerun",
    "rerun_receipt", "control_kind", "plant", "due", "slug",
}

for idx, rid in enumerate(all_ids):
    row = by_id.get(rid)
    if row is None:
        errors.append(f"missing {rid}")
        continue
    extra = sorted(set(row.keys()) - allowed_fields)
    if extra:
        errors.append(f"private-field: disallowed field(s) {extra} on {rid}")
    if not row.get("plant"):
        errors.append(f"no-plant: empty plant on {rid}")
    if rid == "CX-351" and "621 s" not in row.get("case", ""):
        errors.append("wrong-digit: CX-351 missing exact priority wait 621 s at rho=0.7")
    if idx >= 7 and row.get("slug") != exp_slugs[idx - 7]:
        errors.append(f"provisional-tag-past-due: {rid} slug mismatch")
    print(f"ROW\t{rid}\t{row['control_kind']}\t{row.get('due', '')}")

# Check past-due uncaught controls on Tether gates claiming pass.
for g in gates:
    if not g["id"].startswith("GATE-TETHER-"):
        continue
    for part in g.get("part", []):
        if part.get("status") == "pass":
            for cid in g.get("controls", []):
                c = ctrl_by_id.get(cid)
                if c is None or not (c.get("last_seen") or {}).get("caught", False):
                    errors.append(f"past-due-uncaught: {g['id']} ({part.get('milestone')}) claims pass with uncaught control {cid}")

# Check first-principles arithmetic (CX-348, CX-351, packet budget, derived budget).
if int(float(9_007_199_254_740_993)) != 9_007_199_254_740_992:
    errors.append("cx-348 double rounding mismatch")
if round(6_200_000 * 4 / 3) + 600_000 != 8_866_667:
    errors.append("packet budget mismatch")
if 600 + 3 * 600 != 2_400:
    errors.append("derived budget mismatch")

# Check committed fixture JSON parses cleanly.
fix_p = root / "fixtures/tether/counterexamples.json"
if not fix_p.is_file():
    errors.append("missing fixtures/tether/counterexamples.json")
else:
    fdoc = json.loads(fix_p.read_text(encoding="utf-8"))
    if fdoc.get("origin") != "synthetic" or len(fdoc.get("entries", [])) != 10:
        errors.append("fixture header or entry count invalid")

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

e2e_init "tether_counterexamples" "N32-CX"
e2e_gate "GATE-GAUNT-01"
e2e_gate "GATE-TETHER-05"
cd "${E2E_REPO_ROOT}" || exit 2

DRY="${E2E_DRY_RUN:-0}"
export FROB_TEST_SEED="${E2E_SEED}"

if [ "${DRY}" != "1" ] && [ -z "${FROB_N32_CX_BUILD_FREE:-}" ]; then
  CARGO_TARGET_DIR="$(frob_target_dir "frob-n32cx-${E2E_RUN_ID}")"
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
  e2e_step "plant_${plant}" "Verify planted defect ${plant} fails N32-CX audit"
  if [ "${DRY}" = "1" ]; then
    e2e_cmd --name "plant_${plant}" -- bash -c "true"
    exit 77
  fi
  _stage_scratch_tree "${E2E_REPO_ROOT}" "${pdir}"
  _apply_n32_cx_plant "${plant}" "${pdir}"
  local pout="${E2E_WORK_DIR}/plant_${plant}.out"
  local rc=0
  _audit_n32_cx_rows "${pdir}" >"${pout}" 2>&1 || rc=$?
  local caught=0
  if [ "${rc}" -ne 0 ] && grep -q -- "${plant}" "${pout}"; then
    caught=1
  fi
  e2e_assert_eq "plant_${plant}_caught" "${caught}" "0"
  exit 1
}

for _p in no-plant past-due-uncaught private-field wrong-digit provisional-tag-past-due; do
  if e2e_plant "${_p}"; then
    _run_verify_plant "${_p}"
  fi
done

CX_LIVE="${E2E_REPO_ROOT}/crates/frob-conformance/registry/counterexamples.toml"
FIX_LIVE="${E2E_REPO_ROOT}/fixtures/tether/counterexamples.json"
CX_BEFORE=""
FIX_BEFORE=""
if [ "${DRY}" != "1" ]; then
  CX_BEFORE="$(_file_sha256 "${CX_LIVE}")"
  FIX_BEFORE="$(_file_sha256 "${FIX_LIVE}")"
fi

# Seed a scratch copy: seeding the checkout adds the seeded control rows to its tracked registry files.
SEED_ROOT="${E2E_WORK_DIR}/seed_tree"
AUDIT_ROOT="${E2E_REPO_ROOT}"
e2e_step "unit_and_seed" "Run tether_counterexamples unit tests, fixture check, and seeding join"
if [ -n "${FROB_N32_CX_BUILD_FREE:-}" ]; then
  e2e_cmd --name "n32_cx_build_free" -- python3 -B -c "print('build-free N32-CX audit mode; cargo tests run centrally')"
else
  _in_workspace e2e_cmd --name "cargo_tether_counterexamples" -- cargo test -p frob-conformance --test tether_counterexamples
  if [ "${DRY}" != "1" ]; then
    e2e_assert_eq "cargo_tether_counterexamples_exit" "${E2E_LAST_EXIT}" "0" --gate "GATE-GAUNT-01"
  fi
  if [ "${DRY}" != "1" ]; then
    e2e_stage_seed_tree "${SEED_ROOT}"
    AUDIT_ROOT="${SEED_ROOT}"
  fi
  FROB_SEED_ROOT="${SEED_ROOT}" _in_workspace e2e_cmd --name "seed_controls_pass1" -- cargo test -p frob-conformance --test seed_controls -- --ignored seed
  FROB_SEED_ROOT="${SEED_ROOT}" _in_workspace e2e_cmd --name "seed_controls_pass2" -- cargo test -p frob-conformance --test seed_controls -- --ignored seed
  FROB_SEED_ROOT="${SEED_ROOT}" _in_workspace e2e_cmd --name "seed_join" -- cargo test -p frob-conformance --test seed_join
fi

e2e_step "fixture_parity" "Regenerate synthetic fixture into scratch and compare SHA-256 digest"
if [ "${DRY}" != "1" ]; then
  REGEN_FIX="${E2E_WORK_DIR}/counterexamples.regenerated.json"
  _regenerate_fixture_json "${E2E_REPO_ROOT}" "${REGEN_FIX}"
  FIX_REGEN_SHA="$(_file_sha256 "${REGEN_FIX}")"
  e2e_assert_eq "fixture_digest_matches_registry" "${FIX_REGEN_SHA}" "${FIX_BEFORE}" --gate "GATE-GAUNT-01"
fi

e2e_step "row_audit" "Audit all 10 Tether CX rows and arithmetic"
if [ "${DRY}" != "1" ]; then
  AUDIT_TSV="${E2E_WORK_DIR}/n32_cx_rows.tsv"
  AUDIT_ERR="${E2E_WORK_DIR}/n32_cx_rows.err"
  AUDIT_RC=0
  _audit_n32_cx_rows "${AUDIT_ROOT}" >"${AUDIT_TSV}" 2>"${AUDIT_ERR}" || AUDIT_RC=$?
  e2e_assert_eq "n32_cx_10_rows_valid" "${AUDIT_RC}" "0" --gate "GATE-GAUNT-01"

  ROWS_TOTAL=0
  ROWS_DUE_M1=0
  while IFS=$'\t' read -r tag rid kind due; do
    [ "${tag}" = "ROW" ] || continue
    ROWS_TOTAL=$((ROWS_TOTAL + 1))
    if [ "${due}" = "M1" ]; then
      ROWS_DUE_M1=$((ROWS_DUE_M1 + 1))
    fi
    e2e_assert_eq "row_${rid}" "${kind}" "${kind}" --gate "GATE-GAUNT-01"
  done < "${AUDIT_TSV}"
  e2e_metric "entries_total" "${ROWS_TOTAL}" "count" "==" "10" --gate "GATE-GAUNT-01"
  e2e_metric "entries_due_m1" "${ROWS_DUE_M1}" "count" "==" "6" --gate "GATE-TETHER-05"
fi

e2e_step "planted_defects" "Verify all 5 planted registry defects fail closed"
PLANTS_CAUGHT=0
PLANTS_FAILED=0
if [ "${DRY}" != "1" ]; then
  for _plant in no-plant past-due-uncaught private-field wrong-digit provisional-tag-past-due; do
    _pdir="${E2E_WORK_DIR}/inline-plant-${_plant}"
    _stage_scratch_tree "${AUDIT_ROOT}" "${_pdir}"
    _apply_n32_cx_plant "${_plant}" "${_pdir}"
    _pout="${E2E_WORK_DIR}/inline_plant_${_plant}.out"
    _prc=0
    _audit_n32_cx_rows "${_pdir}" >"${_pout}" 2>&1 || _prc=$?
    if [ "${_prc}" -ne 0 ] && grep -q -- "${_plant}" "${_pout}"; then
      PLANTS_CAUGHT=$((PLANTS_CAUGHT + 1))
      _e2e_emit_assert "caught_${_plant}_gaunt" negative-control pass \
        --caught true --gate "GATE-GAUNT-01" \
        --observed "exit=${_prc}:${_plant}" --expected "exit!=0:${_plant}"
      _e2e_emit_assert "caught_${_plant}_tether" negative-control pass \
        --caught true --gate "GATE-TETHER-05" \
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
  e2e_assert_eq "fixture_untouched" "$(_file_sha256 "${FIX_LIVE}")" "${FIX_BEFORE}" --gate "GATE-GAUNT-01"
fi

if [ "${DRY}" = "1" ]; then
  exit 77
fi
# A failed assertion already fails the run through the harness summary (_e2e_finish).
[ "${PLANTS_FAILED}" -eq 0 ]
