#!/usr/bin/env bash
# e2e: bead=N14-CX milestone=M1 labels=skeleton,registry,counterexamples gates=GATE-GAUNT-01,GATE-SKEL-04 seed=0 timeout_s=1800 needs=cpu plants=deleted-entry,empty-plant,late-slug-past-due,boundary-not-control
#
# End-to-end verification of the Skeleton counterexample registry (N14-CX, CX-125..=CX-134 plus
# 3 late entries CX-592..=CX-594, slugs stance-set-in-query, fold-offset-term, reduced-model-mass).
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
dst.mkdir(exist_ok=False, parents=True)
files = [
    "crates/frob-conformance/registry/counterexamples.toml",
    "crates/frob-conformance/registry/allocations.toml",
    "crates/frob-conformance/registry/controls.toml",
    "crates/frob-conformance/registry/control_history.ndjson",
    "registries/gates.toml",
]
if sys.argv[3] == "seed":
    # The seeder may rewrite controls, known answers, findings and the seed map.
    # All registry paths must be private, including those absent at checkout.
    files.extend(["Cargo.toml", "franken-stack.lock", "rust-toolchain.toml"])
    for pattern in ("crates/frob-conformance/registry/*.toml", "registries/*.toml", "crates/*/Cargo.toml", "crates/*/src/planted.rs"):
        files.extend(str(p.relative_to(src)) for p in src.glob(pattern))
    for name in ("docs", "fixtures", "receipts", "crates/frob-conformance/fixtures", "crates/frob-conformance/tests/fixtures"):
        if (src / name).is_dir() and not (dst / name).exists():
            (dst / name).parent.mkdir(parents=True, exist_ok=True)
            (dst / name).symlink_to(src / name, target_is_directory=True)
for rel in sorted(set(files)):
    s = src / rel
    if s.is_file():
        d = dst / rel
        d.parent.mkdir(parents=True, exist_ok=True)
        shutil.copy2(s, d)
PY
}

_apply_n14_cx_plant() {
  local plant="$1" root="$2"
  python3 -B - "${plant}" "${root}" <<'PY'
import pathlib, sys
plant, root = sys.argv[1], pathlib.Path(sys.argv[2])
cx_p = root / "crates/frob-conformance/registry/counterexamples.toml"
raw = cx_p.read_text(encoding="utf-8")
if plant == "deleted-entry":
    s = raw.index('[[cx]]\nid = "CX-134"')
    nxt = raw.find('\n[[cx]]\n', s + 1)
    edited = raw[:s] + (raw[nxt + 1:] if nxt != -1 else "")
    cx_p.write_text(edited, encoding="utf-8")
elif plant == "empty-plant":
    s = raw.index('id = "CX-125"')
    ps = raw.index('plant = [', s)
    pe = raw.index('\n]', ps) + 2
    edited = raw[:ps] + 'plant = []' + raw[pe:]
    cx_p.write_text(edited, encoding="utf-8")
elif plant == "late-slug-past-due":
    s = raw.index('slug = "stance-set-in-query"')
    blk = raw.rindex('[[cx]]', 0, s)
    edited = raw[:blk] + raw[blk:s].replace('id = "CX-592"', 'id = ""', 1) + raw[s:]
    cx_p.write_text(edited, encoding="utf-8")
elif plant == "boundary-not-control":
    s = raw.index('id = "CX-125"')
    es = raw.index('expect = "', s)
    ee = raw.index('"', es + len('expect = "')) + 1
    edited = raw[:es] + 'expect = "the request is refused at the limit"' + raw[ee:]
    cx_p.write_text(edited, encoding="utf-8")
else:
    raise SystemExit(f"unknown plant: {plant}")
assert edited != raw, f"plant {plant} made no change"
PY
}

_audit_n14_cx_rows() {
  local root="$1"
  local mode="${2:-audit}"
  local repo_root="${3:-${E2E_REPO_ROOT:-$(cd "${SCRIPT_DIR}/../.." && pwd -P)}}"
  local lib_dir="${repo_root}/scripts/lib"
  python3 -I -B - "${root}" "${mode}" "${lib_dir}" "${repo_root}" <<'PY'
import json, pathlib, re, sys, tomllib

root = pathlib.Path(sys.argv[1])
sys.path.insert(0, sys.argv[3])
import planted_catalog as pc

catalog_index = pc.PlantedCatalogIndex.for_roots(root, pathlib.Path(sys.argv[4]))
cx_rows = tomllib.loads((root / "crates/frob-conformance/registry/counterexamples.toml").read_text(encoding="utf-8"))["cx"]
alloc_blocks = tomllib.loads((root / "crates/frob-conformance/registry/allocations.toml").read_text(encoding="utf-8"))["block"]
gates = tomllib.loads((root / "registries/gates.toml").read_text(encoding="utf-8"))["gate"]
gate_ids = {g["id"] for g in gates}

registry = root / "crates/frob-conformance/registry"
controls = tomllib.loads((registry / "controls.toml").read_text(encoding="utf-8"))["control"]
hist_path = registry / "control_history.ndjson"
# History is append-only by NC, while the catalogue is keyed by CX.
last, caught = {}, set()
if hist_path.is_file():
    for line in hist_path.read_text(encoding="utf-8").splitlines():
        line = line.strip()
        if not line:
            continue
        rec = json.loads(line)
        nc, outcome = rec["id"], rec["outcome"]
        if outcome not in {"caught", "missed", "caught-unexpected", "stale", "not-yet-due", "obligation"}:
            raise ValueError(f"{hist_path}: {nc} invalid outcome {outcome!r}")
        last[nc] = outcome
        if outcome == "caught":
            caught.add(nc)

errors = []
n14_blks = [b for b in alloc_blocks if b["registry"] == "cx" and b["owner"] == "N14-CX"]
if len(n14_blks) != 1:
    errors.append(f"missing N14-CX block (found {len(n14_blks)})")
    late_ids = []
else:
    blk = n14_blks[0]
    late_ids = [f"CX-{n:03d}" for n in range(blk["first"], blk["last"] + 1)]

exp_slugs = ["stance-set-in-query", "fold-offset-term", "reduced-model-mass"]
for r in cx_rows:
    if r.get("slug") in exp_slugs and not r.get("id"):
        errors.append(f"late-slug-past-due: slug `{r['slug']}` still has empty id")

by_id = {r["id"]: r for r in cx_rows if r.get("id")}
if len(late_ids) != 3 or [by_id.get(i, {}).get("slug") for i in late_ids] != exp_slugs:
    errors.append("late-slug-past-due: allocated Skeleton block does not match its three slugs")
seen = set()
all_ids = [f"CX-{n}" for n in range(125, 135)] + late_ids
cues = ("accepted where", "admitted where", "fails to refuse", "fails to reject", "not refused", "bypasses", "without refusal", "instead of", "fails:", "must fail", "failed", "got accept")
direct_boundary = ("refused at the limit", "refused or sub-cycled", "witness is rejected", "refuses localization", "request is refused")

for rid in all_ids:
    row = by_id.get(rid)
    if row is None:
        errors.append(f"deleted-entry: missing {rid}")
        continue
    plants = row.get("plant", [])
    if not plants:
        errors.append(f"empty-plant: {rid} has empty plant list")
        continue
    if len(plants) != 1 or sum(r.get("id") == rid for r in cx_rows) != 1:
        errors.append(f"{rid}: expected exactly one entry and one plant")
        continue
    p = plants[0]
    pg = p.get("gates") or [g for g in row.get("rule_ids", []) if g in gate_ids]
    if not pg or not set(pg) <= gate_ids:
        errors.append(f"no-gate: {rid} plant {p.get('id')} has unresolved gates {pg}")
    exp = p.get("expect", "").strip()
    lo = exp.lower()
    boundary = "FROB-REF-" in exp or any(d in lo for d in direct_boundary)
    if not p.get("removed_check") and boundary and not any(c in lo for c in cues):
        errors.append(f"boundary-not-control: {rid} plant {p.get('id')} restates boundary refusal")
    matches = [c for c in controls if c["seed"] == rid]
    if len(matches) != 1 and (matches or sys.argv[2] == "seed"):
        errors.append(f"controls.toml: {rid} expected one control, found {len(matches)}")
        continue
    nc, state, gates = "-", "unseeded", pg
    if matches:
        ctrl = matches[0]
        nc, gates = ctrl["id"], ctrl["gate"]
        if nc in seen or not re.fullmatch(r"NC-[0-9]+", nc) or ctrl["kind"] != "mutation":
            errors.append(f"controls.toml: {rid} invalid or duplicate mutation control {nc}")
        seen.add(nc)
        if not gates or not set(gates) <= gate_ids or not set(pg) <= set(gates):
            errors.append(f"controls.toml: {rid} {nc} unresolved gates {gates}, plant requires {pg}")
        # BD-025 omits the default runnable state. Check both directions against
        # `crates/*/src/planted.rs` catalogs so missing plants and forgotten promotions both fail.
        ok, state, expected_state = catalog_index.check_control_state(ctrl)
        if not ok:
            errors.append(
                f"controls.toml: {rid} {nc} unexpected {state} (expected {expected_state})"
            )
        if last.get(nc) == "stale" and state != "obligation":
            state = "stale"
    print("ROW", rid, row["control_kind"], len(plants), p["id"], nc,
          ",".join(gates), state, last.get(nc, "never_run"), int(nc in caught), sep="\t")

if "CX-127" in by_id and by_id["CX-127"].get("same_as") != "CX-021":
    errors.append("CX-127 missing same_as=CX-021")

if errors:
    for e in errors:
        print(f"FAIL: {registry}: {e}", file=sys.stderr)
    raise SystemExit(1)
PY
}

_skel_law_receipt() {
  jq -r '
    ["cx125_masses", "cx126_gyration", "cx127_mass_support", "cx128_two_ticks_feasible",
     "cx129_packet", "cx130_leaf_reuse", "cx131_rank", "cx132_beacons", "cx133_lidar",
     "cx134_threshold", "late_stance", "late_fold", "late_reduced", "cx_registry_skel_complete",
     "cx_entries_have_kind_and_plant", "cx127_same_as_cx021", "cx_late_slugs_mapped",
     "never_failed_controls_listed"] as $laws |
    (.entries | length) == ($laws | length) and
    ([.entries[] | select(.outcome == "pass" and (.measured.value | strings | length > 0)) | .id] | sort)
       == ($laws | map("registry::skel_cx::" + .) | sort)
  ' "$1"
}

# The build-free regression suite also exercises the join on isolated histories.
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
    *) echo "unknown argument: $1" >&2; exit 2 ;;
  esac
done

e2e_init "skel_controls" "N14-CX"
e2e_gate "GATE-GAUNT-01"
e2e_gate "GATE-SKEL-04"
cd "${E2E_REPO_ROOT}" || exit 2

DRY="${E2E_DRY_RUN:-0}"
BUILD_FREE="${FROB_N14_CX_BUILD_FREE:-0}"
case "$BUILD_FREE" in
  0|1) ;;
  *) _e2e_harness_error "FROB_N14_CX_BUILD_FREE must be 0 or 1" ;;
esac
export FROB_TEST_SEED="${E2E_SEED}"

if [[ $DRY != 1 && $BUILD_FREE == 0 ]]; then
  CARGO_TARGET_DIR="$(frob_target_dir "frob-n14cx-${E2E_RUN_ID}")"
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
  e2e_step "plant_${plant}" "Verify planted defect ${plant} fails N14-CX audit"
  if [ "${DRY}" = "1" ]; then
    printf '[dry-run] audit planted %s\n' "$plant"
    exit 77
  fi
  _stage_scratch_tree "${E2E_REPO_ROOT}" "${pdir}"
  _apply_n14_cx_plant "${plant}" "${pdir}"
  local pout="${E2E_WORK_DIR}/plant_${plant}.out"
  local rc=0
  _audit_n14_cx_rows "${pdir}" >"${pout}" 2>&1 || rc=$?
  if [ "$rc" -ne 1 ] || ! grep -Fq "FAIL: ${pdir}/crates/frob-conformance/registry: ${plant}:" "$pout"; then
    cat "$pout" >&2
    _e2e_harness_error "expected the specific ${plant} diagnostic"
  fi
  # A standalone planted run must go red for the named reason.
  e2e_assert_eq "plant_${plant}_caught" "$rc" 0
  exit 1
}

for _p in deleted-entry empty-plant late-slug-past-due boundary-not-control; do
  if e2e_plant "${_p}"; then
    _run_verify_plant "${_p}"
  fi
done
if [[ -n ${E2E_PLANT_FAILURE:-} ]]; then _e2e_harness_error "unknown plant: $E2E_PLANT_FAILURE"; fi

REGISTRY="crates/frob-conformance/registry"
CX_LIVE="${E2E_REPO_ROOT}/$REGISTRY/counterexamples.toml"
CTRL_LIVE="${E2E_REPO_ROOT}/$REGISTRY/controls.toml"
KA_LIVE="${E2E_REPO_ROOT}/$REGISTRY/known_answers.toml"
if [ "${DRY}" != "1" ]; then
  CX_BEFORE="$(_file_sha256 "${CX_LIVE}")"
  CTRL_BEFORE="$(_file_sha256 "${CTRL_LIVE}")"
  KA_BEFORE="$(_file_sha256 "$KA_LIVE")"
fi

_require_exit() {
  e2e_assert_eq "$1" "$E2E_LAST_EXIT" 0 --gate GATE-GAUNT-01
  [[ $E2E_LAST_EXIT == 0 ]] || exit 1
}

e2e_step "unit_and_seed" "Run g0_laws Skeleton CX tests, idempotent seed, and join"
ROOT="$E2E_REPO_ROOT"
MODE=audit
if [[ $BUILD_FREE == 1 ]]; then
  e2e_skip "build-free catalogue audit only, G0 and the seeded join still require Cargo"
else
  export FROB_GAUNTLET_RECEIPTS_DIR="$E2E_WORK_DIR/receipts"
  e2e_tier g0_laws registry::skel_cx
  MODE=seed
  ROOT="$E2E_WORK_DIR/seeded"
  if [[ $DRY != 1 ]]; then
    _require_exit cargo_g0_skel_cx_exit
    measured="$(_skel_law_receipt "$E2E_LAST_RECEIPT")"
    e2e_assert_eq skel_laws_measured "$measured" true --gate GATE-SKEL-04
    [[ $measured == true ]] || exit 1
    _stage_scratch_tree "$E2E_REPO_ROOT" "$ROOT" seed
  fi
  cargo_test=(env "FROB_SEED_ROOT=$ROOT" cargo test --manifest-path "$E2E_REPO_ROOT/Cargo.toml" -j 1 -p frob-conformance)
  for pass in 1 2; do
    e2e_cmd --name "seed_controls_pass$pass" -- "${cargo_test[@]}" --test seed_controls -- --ignored --exact seed --nocapture
    if [[ $DRY != 1 ]]; then
      _require_exit "seed_pass_${pass}_exit"
      digest="$(_file_sha256 "$ROOT/$REGISTRY/controls.toml")"
      if [[ $pass == 1 ]]; then
        first_digest="$digest"
      else
        e2e_assert_eq controls_idempotent_second_seed "$digest" "$first_digest" --gate GATE-GAUNT-01
        e2e_assert_eq second_seed_noop "$(grep -Ec 'seed_controls: .* noop=true ' "$E2E_LAST_STDOUT" || :)" 1
      fi
    fi
  done
  e2e_cmd --name seed_join -- "${cargo_test[@]}" --test seed_join -- --format=pretty --test-threads=1
  if [[ $DRY != 1 ]]; then
    _require_exit seed_join_exit
    e2e_assert_eq joined "$(grep -Fxc 'test join_no_unmatched_row ... ok' "$E2E_LAST_STDOUT" || :)" 1
  fi
fi

e2e_step "row_audit" "Audit all 13 Skeleton CX rows and history"
if [ "${DRY}" != "1" ]; then
  AUDIT_TSV="${E2E_WORK_DIR}/n14_cx_rows.tsv"
  AUDIT_ERR="${E2E_WORK_DIR}/n14_cx_rows.err"
  AUDIT_RC=0
  _audit_n14_cx_rows "$ROOT" "$MODE" >"${AUDIT_TSV}" 2>"${AUDIT_ERR}" || AUDIT_RC=$?
  e2e_assert_eq "n14_cx_13_rows_valid" "${AUDIT_RC}" "0" --gate "GATE-GAUNT-01"
  if [[ $AUDIT_RC != 0 ]]; then cat "$AUDIT_ERR" >&2; exit 1; fi

  ROWS_TOTAL=0
  PLANTS_TOTAL=0
  NEVER_CAUGHT=0
  RUNNABLE=0
  OBLIGATIONS=0
  STALE=0
  CONTROLS=0
  while IFS=$'\t' read -r tag rid kind pcnt plant nc gates state last_out caught; do
    [ "${tag}" = "ROW" ] || continue
    ROWS_TOTAL=$((ROWS_TOTAL + 1))
    PLANTS_TOTAL=$((PLANTS_TOTAL + pcnt))
    e2e_assert_eq "row_${rid}" "${kind}" "mutation" --gate "GATE-GAUNT-01"
    [[ $state != unseeded ]] || continue
    CONTROLS=$((CONTROLS + 1))
    NEVER_CAUGHT=$((NEVER_CAUGHT + 1 - caught))
    case "$state" in
      runnable) RUNNABLE=$((RUNNABLE + 1)) ;;
      obligation) OBLIGATIONS=$((OBLIGATIONS + 1)) ;;
      stale) STALE=$((STALE + 1)) ;;
    esac
    e2e_metric "control/$nc/$rid/$kind/$plant/$gates/$state/$last_out" "$caught" ever_caught --observe
  done < "${AUDIT_TSV}"
  e2e_metric "entries_total" "${ROWS_TOTAL}" "count" "==" "13" --gate "GATE-GAUNT-01"
  e2e_metric plants_total "$PLANTS_TOTAL" count == 13 --gate GATE-SKEL-04
  if [[ $MODE == seed ]]; then
    e2e_metric controls_total "$CONTROLS" count == 13 --gate GATE-SKEL-04
  else
    e2e_metric controls_total "$CONTROLS" count --observe
  fi
  e2e_metric controls_unseeded "$((ROWS_TOTAL - CONTROLS))" count --observe
  e2e_metric controls_runnable "$RUNNABLE" count --observe
  e2e_metric controls_obligations "$OBLIGATIONS" count --observe
  e2e_metric controls_stale "$STALE" count --observe
  e2e_metric controls_never_seen_to_fail "$NEVER_CAUGHT" count --observe
fi

e2e_step "planted_defects" "Verify all 4 planted Skeleton catalogue defects fail closed"
PLANTS_CAUGHT=0
PLANTS_FAILED=0
if [ "${DRY}" != "1" ]; then
  for _plant in deleted-entry empty-plant late-slug-past-due boundary-not-control; do
    _pdir="${E2E_WORK_DIR}/inline-plant-${_plant}"
    _stage_scratch_tree "$ROOT" "${_pdir}"
    _apply_n14_cx_plant "${_plant}" "${_pdir}"
    _pout="${E2E_WORK_DIR}/inline_plant_${_plant}.out"
    _prc=0
    _audit_n14_cx_rows "${_pdir}" >"${_pout}" 2>&1 || _prc=$?
    if [ "${_prc}" -eq 1 ] && grep -Fq "FAIL: ${_pdir}/crates/frob-conformance/registry: ${_plant}:" "${_pout}"; then
      PLANTS_CAUGHT=$((PLANTS_CAUGHT + 1))
      _e2e_emit_assert "caught_${_plant}_gaunt" negative-control pass \
        --caught true --gate "GATE-GAUNT-01" \
        --observed "exit=${_prc}:${_plant}" --expected "exit!=0:${_plant}"
      _e2e_emit_assert "caught_${_plant}_skel" negative-control pass \
        --caught true --gate "GATE-SKEL-04" \
        --observed "exit=${_prc}:${_plant}" --expected "exit!=0:${_plant}"
    else
      cat "$_pout" >&2
      PLANTS_FAILED=$((PLANTS_FAILED + 1))
      _e2e_emit_assert "caught_${_plant}_gaunt" negative-control fail \
        --caught false --gate "GATE-GAUNT-01" \
        --observed "exit=${_prc}" --expected "exit!=0:${_plant}"
    fi
  done
  e2e_metric "plants_caught" "${PLANTS_CAUGHT}" "count" "==" "4" --gate "GATE-GAUNT-01"
  e2e_assert_eq "registry_untouched" "$(_file_sha256 "${CX_LIVE}")" "${CX_BEFORE}" --gate "GATE-GAUNT-01"
  e2e_assert_eq "controls_untouched" "$(_file_sha256 "${CTRL_LIVE}")" "${CTRL_BEFORE}" --gate "GATE-GAUNT-01"
  e2e_assert_eq known_answers_untouched "$(_file_sha256 "$KA_LIVE")" "$KA_BEFORE" --gate GATE-GAUNT-01
fi

if [ "${DRY}" = "1" ]; then
  exit 77
fi
# A failed assertion already fails the run through the harness summary (_e2e_finish).
[ "${PLANTS_FAILED}" -eq 0 ]
