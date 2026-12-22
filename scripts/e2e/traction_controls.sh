#!/usr/bin/env bash
# e2e: bead=N18-CX milestone=M1 labels=traction,registry,counterexamples gates=GATE-GAUNT-01,GATE-TRAC-06 seed=0 timeout_s=1800 needs=cpu plants=no-carrier,empty-control-kind,relabelled-design,rerun-disagrees-with-pilot,unallocated-number
#
# End-to-end verification of the Traction counterexample registry (N18-CX, CX-167..=CX-183 plus
# 4 late entries CX-582..=CX-585, slugs trac-arc, trac-resid, trac-lambda, trac-mode).
# Never mutates committed files or deletes files/dirs (Rule 6).
# Bash 3.2 (macOS) and Linux compatible.

set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)"
# shellcheck source=scripts/e2e/lib.sh
source "${SCRIPT_DIR}/lib.sh"

_file_sha256() {
  python3 -B - "$1" <<'PY'
import hashlib, pathlib, sys
print(hashlib.sha256(pathlib.Path(sys.argv[1]).read_bytes()).hexdigest())
PY
}

_stage_scratch_tree() {
  local src="$1" dst="$2"
  python3 -I -B - "${src}" "${dst}" "${3:-audit}" <<'PY'
import pathlib, shutil, sys
src, dst = pathlib.Path(sys.argv[1]), pathlib.Path(sys.argv[2])
dst.mkdir(parents=True, exist_ok=False)
reg = pathlib.Path("crates/frob-conformance/registry")
files = {reg / name for name in ("counterexamples.toml", "allocations.toml", "controls.toml",
                                 "pilots.toml", "seed_map.toml", "seed_findings.toml",
                                 "control_history.ndjson")}
files.add(pathlib.Path("registries/gates.toml"))
if sys.argv[3] == "seed":
    # Private files even for the seed map, findings and known answers.
    files.update(map(pathlib.Path, ["Cargo.toml", "franken-stack.lock", "rust-toolchain.toml"]))
    for pattern in (str(reg / "*.toml"), "registries/*.toml", "crates/*/Cargo.toml", "crates/*/src/planted.rs"):
        files.update(p.relative_to(src) for p in src.glob(pattern))
    for name in ("docs", "fixtures", "receipts", "crates/frob-conformance/fixtures", "crates/frob-conformance/tests/fixtures"):
        if (src / name).is_dir() and not (dst / name).exists():
            (dst / name).parent.mkdir(parents=True, exist_ok=True)
            (dst / name).symlink_to(src / name, target_is_directory=True)
for rel in sorted(files):
    s = src / rel
    if s.is_file():
        d = dst / rel
        d.parent.mkdir(parents=True, exist_ok=True)
        shutil.copy2(s, d)
PY
}

_apply_n18_cx_plant() {
  local plant="$1" root="$2"
  python3 -B - "${plant}" "${root}" <<'PY'
import pathlib, sys
plant, root = sys.argv[1], pathlib.Path(sys.argv[2])
cx_p = root / "crates/frob-conformance/registry/counterexamples.toml"
raw = cx_p.read_text(encoding="utf-8")
if plant == "no-carrier":
    edited = raw.replace('id = "N18a-03:cx-167"', 'id = "cx-167"', 1)
elif plant == "empty-control-kind":
    s = raw.index('id = "CX-167"')
    e = raw.index('due = ', s)
    edited = raw[:s] + raw[s:e].replace('control_kind = "mutation"', 'control_kind = ""', 1) + raw[e:]
elif plant == "relabelled-design":
    s = raw.index('id = "CX-182"')
    e = raw.index('due = ', s)
    edited = raw[:s] + raw[s:e].replace('label = "FACT sibling planar-drive integrator at pinned commit (BD-033 INT-FSIM-05)"', 'label = "DESIGN"', 1) + raw[e:]
elif plant == "rerun-disagrees-with-pilot":
    s = raw.index('id = "CX-176"')
    e = raw.index('due = ', s)
    current = "true" if "rerun = true" in raw[s:e] else "false"
    other = "false" if current == "true" else "true"
    edited = raw[:s] + raw[s:e].replace(f"rerun = {current}", f"rerun = {other}", 1) + raw[e:]
elif plant == "unallocated-number":
    s = raw.index('slug = "trac-mode"')
    blk = raw.rindex('[[cx]]', 0, s)
    edited = raw[:blk] + raw[blk:s].replace('id = "CX-585"', 'id = "CX-998"', 1) + raw[s:]
else:
    raise SystemExit(f"unknown plant: {plant}")
assert edited != raw, f"plant {plant} made no change"
cx_p.write_text(edited, encoding="utf-8")
PY
}

_audit_n18_cx_rows() {
  local root="$1"
  local mode="${2:-audit}"
  local repo_root="${3:-${E2E_REPO_ROOT:-$(cd "${SCRIPT_DIR}/../.." && pwd -P)}}"
  local lib_dir="${repo_root}/scripts/lib"
  python3 -I -B - "${root}" "${mode}" "${lib_dir}" "${repo_root}" <<'PY'
import json, pathlib, sys, tomllib
from collections import Counter

root = pathlib.Path(sys.argv[1])
sys.path.insert(0, sys.argv[3])
import planted_catalog as pc

catalog_index = pc.PlantedCatalogIndex.for_roots(root, pathlib.Path(sys.argv[4]))
reg = root / "crates/frob-conformance/registry"
def read(path, key):
    with path.open("rb") as src:
        return tomllib.load(src).get(key, [])

cx_rows = read(reg / "counterexamples.toml", "cx")
alloc_blocks = read(reg / "allocations.toml", "block")
pilots = read(reg / "pilots.toml", "pilot")
pt19 = next(p for p in pilots if p["id"] == "PILOT-PT-19")
gate_ids = {g["id"] for g in read(root / "registries/gates.toml", "gate")}
controls = read(reg / "controls.toml", "control")
seed_map = read(reg / "seed_map.toml", "entry") if (reg / "seed_map.toml").exists() else []
last_outcome = {}
history = reg / "control_history.ndjson"
if history.exists():
    for line in history.read_text(encoding="utf-8").splitlines():
        if line.strip():
            rec = json.loads(line)
            if rec["outcome"] not in {"caught", "missed", "caught-unexpected", "stale", "not-yet-due", "obligation"}:
                raise ValueError(f"{history}: {rec['id']} invalid outcome {rec['outcome']!r}")
            last_outcome[rec["id"], rec["gate"]] = rec["outcome"]

errors = []
n18_blks = [b for b in alloc_blocks if b["registry"] == "cx" and b["owner"] == "N18-CX"]
if len(n18_blks) != 1:
    errors.append(f"expected 1 N18-CX block, found {len(n18_blks)}")
    late_ids = []
    block_range = set()
else:
    blk = n18_blks[0]
    first, last = blk.get("first"), blk.get("last")
    late_ids = [f"CX-{n:03d}" for n in range(first, last + 1)]
    block_range = set(range(first, last + 1))

exp_slugs = ["trac-arc", "trac-resid", "trac-lambda", "trac-mode"]
by_id = {r["id"]: r for r in cx_rows}
if [by_id.get(i, {}).get("slug") for i in late_ids] != exp_slugs:
    errors.append("unallocated-number: four late tags must occupy the issued block in order")

for r in cx_rows:
    if r.get("slug") in exp_slugs:
        num = int(r["id"].split("-")[1])
        if num not in block_range:
            errors.append(f"unallocated-number: {r['slug']} carries {r['id']} outside N18-CX block")

all_ids = [f"CX-{n}" for n in range(167, 184)] + late_ids
findings = read(reg / "seed_findings.toml", "finding")
for finding in findings:
    if finding["entry"] in all_ids and not finding.get("disposition"):
        print("FINDING", finding["entry"], finding["reason"], sep="\t")
kinds = {"CX-168": "planted-world", "CX-170": "planted-design", "CX-173": "planted-design",
         "CX-176": "planted-input", "CX-182": "planted-input"}
seen = set()
counts = Counter(r["id"] for r in cx_rows)

for rid in all_ids:
    row = by_id.get(rid)
    if row is None:
        errors.append(f"unallocated-number: missing {rid}")
        continue
    ck = row.get("control_kind", "")
    if ck != kinds.get(rid, "mutation"):
        errors.append(f"empty-control-kind: invalid control_kind `{ck}` on {rid}")
    plants = row.get("plant", [])
    expected = 2 if rid == "CX-169" else 1
    if counts[rid] != 1 or len(plants) != expected:
        errors.append(f"no-carrier: {rid} needs a single entry and {expected} plant(s)")
        continue
    if rid == "CX-176":
        # The Rust validator additionally derives status from the actual pilot evidence.
        reproduced = pt19["status"] == "reproduced"
        receipt = row.get("rerun_receipt", "")
        if row.get("rerun") is not reproduced or bool(receipt) != reproduced or (
            reproduced and not any(result["receipt"] == receipt for result in pt19.get("result", []))
        ):
            errors.append("rerun-disagrees-with-pilot: CX-176 needs the status and receipt of PILOT-PT-19")
    if rid == "CX-182":
        if not row.get("label", "").startswith("FACT "):
            errors.append("relabelled-design: CX-182 must carry FACT label")
    print("ROW", rid, ck, kinds.get(rid, "mutation"), sep="\t")
    by_seed = [c for c in controls if c["seed"] == rid]
    if (sys.argv[2] == "seed" or by_seed) and len(by_seed) != expected:
        errors.append(f"controls.toml: {rid} expected {expected} control(s), found {len(by_seed)}")
    for p in plants:
        plant = p.get("id", "")
        required = p.get("gates", [])
        if ":" not in plant or not all(plant.split(":", 1)):
            errors.append(f"no-carrier: plant `{plant}` on {rid} missing carrier prefix")
        if not required or not set(required) <= gate_ids:
            errors.append(f"unresolved-gate: {rid} {plant} {required}")
        if not by_seed:
            continue
        # CX-169 protects two different gates. Resolving by CX alone would
        # attribute the lockstep run to the transactional plant or vice versa.
        ids = [m["nc"] for m in seed_map if (m["seed"], m["plant"]) == (rid, plant)]
        found = [c for c in by_seed if c["id"] in ids]
        if len(ids) != 1 or len(found) != 1 or ids[0] in seen:
            errors.append(f"seed_map.toml: {rid} {plant} needs a distinct NC, found {ids}")
            continue
        ctrl, nc = found[0], ids[0]
        seen.add(nc)
        gates = set(ctrl["gate"])
        if not set(required) <= gates <= gate_ids or (rid == "CX-169" and gates != set(required)):
            errors.append(f"controls.toml: {rid} {plant} {nc} wrong gates {sorted(gates)}")
        if ctrl["kind"] != ck or (ck == "mutation" and ctrl.get("feature") != p.get("feature")):
            errors.append(f"controls.toml: {rid} {plant} {nc} wrong kind or feature")
        # An NC can guard two gates. A later catch in one cannot clear a
        # stale or missed result in the other. Keep the two columns aligned.
        ordered = sorted(gates)
        outcomes = [last_outcome.get((nc, gate), "never_run") for gate in ordered]
        obligation = not row["numeric"] or row.get("rerun") is False
        ok, state, expected_state = catalog_index.check_control_state(
            ctrl, catalogue_obligation=obligation
        )
        if not ok:
            errors.append(f"controls.toml: {rid} {nc} unexpected {state} (expected {expected_state})")
        if "stale" in outcomes and state != "obligation":
            state = "stale"
        print("CONTROL", rid, plant, nc, ",".join(ordered), state, ",".join(outcomes), sep="\t")

if errors:
    for e in errors:
        print(f"FAIL: {e}", file=sys.stderr)
    raise SystemExit(1)
PY
}

if [[ ${BASH_SOURCE[0]} != "$0" ]]; then return 0; fi
while [ "$#" -gt 0 ]; do
  case "$1" in
    --dry-run) export E2E_DRY_RUN=1; shift ;;
    --plant|--verify-plant)
      [ "$#" -ge 2 ] || { echo "missing argument for $1" >&2; exit 2; }
      export E2E_PLANT_FAILURE="$2"; shift 2 ;;
    --plant=*|--verify-plant=*)
      export E2E_PLANT_FAILURE="${1#*=}"; shift ;;
    --seed) [ "$#" -ge 2 ] || exit 2; export FROB_E2E_SEED="$2"; shift 2 ;;
    --seed=*) export FROB_E2E_SEED="${1#*=}"; shift ;;
    *) echo "unknown option: $1" >&2; exit 2 ;;
  esac
done

e2e_init "traction_controls" "N18-CX"
e2e_gate "GATE-GAUNT-01"
e2e_gate "GATE-TRAC-06"
cd "${E2E_REPO_ROOT}" || exit 2

DRY="${E2E_DRY_RUN:-0}"
BUILD_FREE="${FROB_N18_CX_BUILD_FREE:-0}"
case "$BUILD_FREE" in
  0|1) ;;
  *) _e2e_harness_error "FROB_N18_CX_BUILD_FREE must be 0 or 1" ;;
esac
export FROB_TEST_SEED="${E2E_SEED}"

if [[ $DRY != 1 && $BUILD_FREE == 0 ]]; then
  CARGO_TARGET_DIR="$(frob_target_dir "frob-n18cx-${E2E_RUN_ID}")"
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
  e2e_step "plant_${plant}" "Verify planted defect ${plant} fails N18-CX audit"
  if [ "${DRY}" = "1" ]; then
    printf '[dry-run] audit planted %s\n' "$plant"
    exit 77
  fi
  _stage_scratch_tree "${E2E_REPO_ROOT}" "${pdir}"
  _apply_n18_cx_plant "${plant}" "${pdir}"
  local pout="${E2E_WORK_DIR}/plant_${plant}.out"
  local rc=0
  _audit_n18_cx_rows "${pdir}" >"${pout}" 2>&1 || rc=$?
  if [[ $rc != 1 ]] || ! grep -Fq "FAIL: $plant:" "$pout"; then
    cat "$pout" >&2
    _e2e_harness_error "expected a specific $plant diagnostic"
  fi
  e2e_assert_eq "plant_${plant}_caught" "$rc" 0
  exit 1
}

for _p in no-carrier empty-control-kind relabelled-design rerun-disagrees-with-pilot unallocated-number; do
  if e2e_plant "${_p}"; then
    _run_verify_plant "${_p}"
  fi
done

if [[ -n ${E2E_PLANT_FAILURE:-} ]]; then _e2e_harness_error "unknown plant $E2E_PLANT_FAILURE"; fi
REGISTRY=crates/frob-conformance/registry
CX_LIVE="$E2E_REPO_ROOT/$REGISTRY/counterexamples.toml"
CTRL_LIVE="$E2E_REPO_ROOT/$REGISTRY/controls.toml"
KA_LIVE="$E2E_REPO_ROOT/$REGISTRY/known_answers.toml"
if [ "${DRY}" != "1" ]; then
  CX_BEFORE="$(_file_sha256 "${CX_LIVE}")"
  CTRL_BEFORE="$(_file_sha256 "${CTRL_LIVE}")"
  KA_BEFORE="$(_file_sha256 "$KA_LIVE")"
fi

_require_success() {
  e2e_assert_eq "$1" "$E2E_LAST_EXIT" 0 --gate GATE-GAUNT-01
  [[ $E2E_LAST_EXIT == 0 ]] || exit 1
}

e2e_step "unit_and_seed" "Run traction_counterexamples unit tests, idempotent seed, and join"
ROOT="$E2E_REPO_ROOT"
MODE=audit
if [[ $BUILD_FREE == 1 ]]; then
  e2e_skip "build-free catalogue audit only, traction_counterexamples and seeded join pending"
else
  cargo_test=(cargo test --manifest-path "$E2E_REPO_ROOT/Cargo.toml" -j 1 -p frob-conformance)
  pretty=(--format=pretty --test-threads=1)
  e2e_cmd --name cargo_traction_counterexamples -- "${cargo_test[@]}" --test traction_counterexamples -- "${pretty[@]}"
  ROOT="$E2E_WORK_DIR/seeded"
  MODE=seed
  if [[ $DRY != 1 ]]; then
    _require_success cargo_traction_counterexamples_exit
    for law in cx167_enclosures cx169_thin_barrier cx170_thin_plate cx171_coupling cx172_backlash \
        cx173_skid cx175_unscaled_tolerance cx176_half cx177_stefan cx178_boundary_lubrication \
        cx179_strip cx181_associated_separation cx182_chord arc resid lambda mode cx_traction_kinds_plants; do
      e2e_assert_eq "ran_$law" "$(grep -Fxc "test $law ... ok" "$E2E_LAST_STDOUT" || :)" 1
    done
    _stage_scratch_tree "$E2E_REPO_ROOT" "$ROOT" seed
  fi
  seeded_test=(env "FROB_SEED_ROOT=$ROOT" "${cargo_test[@]}")
  for pass in 1 2; do
    e2e_cmd --name "seed_controls_pass$pass" -- "${seeded_test[@]}" --test seed_controls -- --ignored --exact seed --nocapture
    if [[ $DRY != 1 ]]; then
      _require_success "seed_pass_${pass}_exit"
      digest="$(_file_sha256 "$ROOT/$REGISTRY/controls.toml")"
      if [[ $pass == 1 ]]; then
        first_digest="$digest"
      else
        e2e_assert_eq controls_idempotent "$digest" "$first_digest" --gate GATE-GAUNT-01
        e2e_assert_eq second_seed_noop "$(grep -Ec 'seed_controls: .* noop=true ' "$E2E_LAST_STDOUT" || :)" 1
      fi
    fi
  done
  e2e_cmd --name seed_join -- "${seeded_test[@]}" --test seed_join -- "${pretty[@]}"
  if [[ $DRY != 1 ]]; then
    _require_success join_exit
    e2e_assert_eq joined "$(grep -Fxc 'test join_no_unmatched_row ... ok' "$E2E_LAST_STDOUT" || :)" 1
  fi
fi

e2e_step "row_audit" "Audit all 21 Traction CX rows"
if [ "${DRY}" != "1" ]; then
  AUDIT_TSV="${E2E_WORK_DIR}/n18_cx_rows.tsv"
  AUDIT_ERR="${E2E_WORK_DIR}/n18_cx_rows.err"
  AUDIT_RC=0
  _audit_n18_cx_rows "$ROOT" "$MODE" >"${AUDIT_TSV}" 2>"${AUDIT_ERR}" || AUDIT_RC=$?
  if [[ $AUDIT_RC != 0 ]]; then
    e2e_assert_eq n18_cx_21_rows_valid "exit=$AUDIT_RC $(head -1 "$AUDIT_ERR")" 0 --gate GATE-GAUNT-01
    printf 'Failed Traction audit of %s/%s\n' "$ROOT" "$REGISTRY" >&2
    cat "$AUDIT_ERR" >&2
    exit 1
  fi
  e2e_assert_eq n18_cx_21_rows_valid "$AUDIT_RC" 0 --gate GATE-GAUNT-01

  ROWS_TOTAL=0
  FINDINGS=0
  RUNNABLE=0
  STALE=0
  OBLIGATIONS=0
  while IFS=$'\t' read -r tag rid field1 field2 gates state last; do
    if [[ $tag == FINDING ]]; then
      FINDINGS=$((FINDINGS + 1))
      e2e_metric "finding/$rid/$field1" 1 finding --observe
      continue
    fi
    if [[ $tag == ROW ]]; then
      ROWS_TOTAL=$((ROWS_TOTAL + 1))
      kind=$field1 expected_kind=$field2
      e2e_assert_eq "row_${rid}" "$kind" "$expected_kind" --gate GATE-GAUNT-01
      continue
    fi
    plant=$field1 nc=$field2
    case "$state" in
      runnable) RUNNABLE=$((RUNNABLE + 1)) ;;
      obligation) OBLIGATIONS=$((OBLIGATIONS + 1)) ;;
      stale) STALE=$((STALE + 1)) ;;
      *) _e2e_harness_error "unknown control state $state" ;;
    esac
    e2e_metric "control/$nc/$rid/$plant/$gates/$state/$last" 1 control --observe
  done < "${AUDIT_TSV}"
  e2e_metric "entries_total" "${ROWS_TOTAL}" "count" "==" "21" --gate "GATE-GAUNT-01"
  TOTAL=$((RUNNABLE + STALE + OBLIGATIONS))
  if [[ $MODE == seed ]]; then
    e2e_metric controls_total "$TOTAL" count == 22 --gate GATE-TRAC-06
  else
    e2e_metric controls_total "$TOTAL" count --observe
  fi
  e2e_metric controls_unseeded "$((22 - TOTAL))" count --observe
  e2e_metric open_findings "$FINDINGS" count --observe
  e2e_metric controls_runnable "$RUNNABLE" count --observe
  e2e_metric controls_obligations "$OBLIGATIONS" count --observe
  e2e_metric controls_stale "$STALE" count --observe
fi

e2e_step "planted_defects" "Verify all 5 planted registry defects fail closed"
PLANTS_CAUGHT=0
PLANTS_FAILED=0
if [ "${DRY}" != "1" ]; then
  for _plant in no-carrier empty-control-kind relabelled-design rerun-disagrees-with-pilot unallocated-number; do
    _pdir="${E2E_WORK_DIR}/inline-plant-${_plant}"
    _stage_scratch_tree "$ROOT" "${_pdir}"
    _apply_n18_cx_plant "${_plant}" "${_pdir}"
    _pout="${E2E_WORK_DIR}/inline_plant_${_plant}.out"
    _prc=0
    _audit_n18_cx_rows "${_pdir}" >"${_pout}" 2>&1 || _prc=$?
    if [[ $_prc == 1 ]] && grep -Fq "FAIL: $_plant:" "$_pout"; then
      PLANTS_CAUGHT=$((PLANTS_CAUGHT + 1))
      _e2e_emit_assert "caught_${_plant}_gaunt" negative-control pass \
        --caught true --gate "GATE-GAUNT-01" \
        --observed "exit=${_prc}:${_plant}" --expected "exit!=0:${_plant}"
      _e2e_emit_assert "caught_${_plant}_trac" negative-control pass \
        --caught true --gate "GATE-TRAC-06" \
        --observed "exit=${_prc}:${_plant}" --expected "exit!=0:${_plant}"
    else
      cat "$_pout" >&2
      PLANTS_FAILED=$((PLANTS_FAILED + 1))
      _e2e_emit_assert "caught_${_plant}_gaunt" negative-control fail \
        --caught false --gate "GATE-GAUNT-01" \
        --observed "exit=${_prc}" --expected "exit!=0:${_plant}"
    fi
  done
  e2e_metric "plants_caught" "${PLANTS_CAUGHT}" "count" "==" "5" --gate "GATE-GAUNT-01"
  e2e_assert_eq "registry_untouched" "$(_file_sha256 "${CX_LIVE}")" "${CX_BEFORE}" --gate "GATE-GAUNT-01"
  e2e_assert_eq "controls_untouched" "$(_file_sha256 "${CTRL_LIVE}")" "${CTRL_BEFORE}" --gate "GATE-GAUNT-01"
  e2e_assert_eq known_answers_untouched "$(_file_sha256 "$KA_LIVE")" "$KA_BEFORE" --gate GATE-GAUNT-01
fi

if [ "${DRY}" = "1" ]; then
  exit 77
fi
# A failed assertion already fails the run through the harness summary (_e2e_finish).
[ "${PLANTS_FAILED}" -eq 0 ]
