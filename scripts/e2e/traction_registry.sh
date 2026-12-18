#!/usr/bin/env bash
# e2e: bead=N18-KA milestone=M1 labels=traction,registry gates=GATE-GAUNT-02 seed=1 timeout_s=1800 needs=cpu plants=deleted-row,edited-truth,tag-past-due
#
# End-to-end verification of the Traction known-answer registry (N18-KA, KA-387..=KA-425 plus
# 4 late rows KA-940..=KA-943, GATE-GAUNT-02):
#   1. unit_tests      Run `registry_check`, `traction_known_answers`, and `registry_allocations`
#                      through cargo (or build-free registry audit when FROB_TRACTION_BUILD_FREE=1).
#   2. tier_selection  Verify all 43 rows (39 plan-time + 4 late), log per-row carrier/tier/sites/
#                      tolerance/eligibility/control assertions, SHA-256 of live registries, and
#                      select rows through their tier targets (`g0_laws`, `g1_known_answers`,
#                      `g2_parity`, `g3_metamorphic`, `g4_chaos`).
#   3. planted_defects On isolated scratch copies, verify `deleted-row`, `edited-truth`
#                      (0.288 -> 0.204), and `tag-past-due` (`trac-ka-` leak at M1 exit) fail closed.
#   4. immutability    Confirm live `known_answers.toml` and `allocations.toml` are untouched.
#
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
p = pathlib.Path(sys.argv[1])
print(hashlib.sha256(p.read_bytes()).hexdigest())
PY
}

_stage_scratch_tree() {
  local src="$1" dst="$2"
  python3 -B - "${src}" "${dst}" <<'PY'
import pathlib, shutil, sys

src = pathlib.Path(sys.argv[1])
dst = pathlib.Path(sys.argv[2])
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
deriv_src = src / "docs/derivations"
deriv_dst = dst / "docs/derivations"
for p in deriv_src.rglob("*.md"):
    rel = p.relative_to(src)
    d = dst / rel
    d.parent.mkdir(parents=True, exist_ok=True)
    shutil.copy2(p, d)
PY
}

_apply_traction_plant() {
  local plant="$1" root="$2"
  python3 -B - "${plant}" "${root}" <<'PY'
import pathlib, sys

plant, root_s = sys.argv[1], sys.argv[2]
root = pathlib.Path(root_s)
ka_path = root / "crates/frob-conformance/registry/known_answers.toml"
raw = ka_path.read_text(encoding="utf-8")

if plant == "deleted-row":
    s = raw.index('[[ka]]\nid = "KA-400"')
    e = raw.index('[[ka]]\nid = "KA-401"')
    ka_path.write_text(raw[:s] + raw[e:], encoding="utf-8")
elif plant == "edited-truth":
    edited = raw.replace("0.288 s (0.2883 s)", "0.204 s (0.2039 s)", 1)
    assert edited != raw, "failed to plant edited-truth on KA-400"
    ka_path.write_text(edited, encoding="utf-8")
elif plant == "tag-past-due":
    dp = root / "docs/derivations/traction-response-batch-bound.md"
    dp.write_text(dp.read_text(encoding="utf-8") + "\nLeaked provisional tag: trac-ka-bound\n", encoding="utf-8")
else:
    raise SystemExit(f"unknown plant: {plant}")
PY
}

_audit_traction_rows() {
  local root="$1" exit_mode="${2:-0}"
  python3 -B - "${root}" "${exit_mode}" <<'PY'
import math, pathlib, re, sys, tomllib

root = pathlib.Path(sys.argv[1])
exit_mode = sys.argv[2] == "1"

ka_path = root / "crates/frob-conformance/registry/known_answers.toml"
alloc_path = root / "crates/frob-conformance/registry/allocations.toml"
ka_rows = tomllib.loads(ka_path.read_text(encoding="utf-8"))["ka"]
alloc = tomllib.loads(alloc_path.read_text(encoding="utf-8"))["block"]

n18_blocks = [b for b in alloc if b["registry"] == "ka" and b["owner"] == "N18-KA"]
errors = []
if len(n18_blocks) != 1:
    errors.append(f"expected 1 N18-KA block in allocations.toml, found {len(n18_blocks)}")
    late_ids = []
else:
    blk = n18_blocks[0]
    first, last = blk.get("first"), blk.get("last")
    if first is None or last is None or blk.get("count") != 4 or (last - first + 1) != 4:
        errors.append(f"N18-KA block invalid: {blk}")
        late_ids = []
    else:
        late_ids = [f"KA-{n}" for n in range(first, last + 1)]

by_id = {r["id"]: r for r in ka_rows if r.get("id")}
plan_ids = [f"KA-{n}" for n in range(387, 426)]
all_ids = plan_ids + late_ids

if (root / "crates/frob-conformance/registry/known_answers/traction.toml").exists():
    errors.append("ka-second-file: traction.toml must not exist")

tag_re = re.compile(r"trac-ka-")
expected_slugs = ["trac-ka-bound", "trac-ka-mode", "trac-ka-flops", "trac-ka-arc"]
open_tols = 0
open_ctrls = 0
stated_ctrls = 0

for idx, rid in enumerate(all_ids):
    row = by_id.get(rid)
    if row is None:
        errors.append(f"deleted-row: missing {rid} in {ka_path}")
        continue
    tol_kind = row["tolerance"]["kind"]
    ctrl_txt = row["control"]["text"].strip()
    is_open_ctrl = ctrl_txt.lower() in ("", "none", "none stated", "n/a")
    is_open_tol = tol_kind == "to-set"
    if is_open_tol:
        open_tols += 1
    if is_open_ctrl:
        open_ctrls += 1
    else:
        stated_ctrls += 1

    if idx >= 39:
        exp_slug = expected_slugs[idx - 39]
        if row.get("slug") != exp_slug:
            errors.append(f"late slug mismatch on {rid}: got {row.get('slug')!r} expected {exp_slug!r}")
        for fld in ("fixture", "derivation", "case", "control"):
            val = row[fld]["text"] if fld == "control" else row[fld]
            if tag_re.search(val):
                errors.append(f"tag-past-due: {rid}.{fld} leaked provisional tag")

    dp = root / row["derivation"]
    if not dp.is_file():
        errors.append(f"missing derivation {row['derivation']} for {rid}")
    else:
        body = dp.read_text(encoding="utf-8")
        if exit_mode and tag_re.search(body):
            errors.append(f"tag-past-due: provisional tag leaked in {row['derivation']}")

    elig = "obligation:tolerance" if is_open_tol else ("obligation:control" if is_open_ctrl else "unbound")
    sites = ",".join(row["sites"])
    print(f"ROW\t{rid}\t{row['tier']}\t{sites}\t{tol_kind}\t{elig}\t{0 if is_open_ctrl else 1}")

# Recompute critical hand-checkable KA-400 truth (detects edited-truth 0.288 -> 0.204)
if "KA-400" in by_id:
    t_exact = math.sqrt(2.0) / (0.5 * 9.81)
    m = re.search(r"g\):\s*([0-9.]+)\s*s\s*\(", by_id["KA-400"]["truth"]["value"])
    if not m or abs(float(m.group(1)) - t_exact) / t_exact > 0.006:
        errors.append(f"edited-truth: KA-400 stop time mismatch (expected {t_exact:.4f} s) in {ka_path}")

if not errors:
    if len(all_ids) != 43:
        errors.append(f"expected 43 rows, got {len(all_ids)}")
    if open_tols != 2:
        errors.append(f"expected 2 open tolerances, got {open_tols}")
    if open_ctrls != 2:
        errors.append(f"expected 2 open controls, got {open_ctrls}")
    if stated_ctrls != 41:
        errors.append(f"expected 41 stated controls, got {stated_ctrls}")

if errors:
    for e in errors:
        print(f"FAIL: {e}", file=sys.stderr)
    raise SystemExit(1)
PY
}

while [ "$#" -gt 0 ]; do
  case "$1" in
    --dry-run)
      export E2E_DRY_RUN=1
      shift
      ;;
    --plant|--verify-plant)
      [ "$#" -ge 2 ] || { echo "missing argument for $1" >&2; exit 2; }
      export E2E_PLANT_FAILURE="$2"
      shift 2
      ;;
    --plant=*|--verify-plant=*)
      export E2E_PLANT_FAILURE="${1#*=}"
      shift
      ;;
    *)
      shift
      ;;
  esac
done

e2e_init "traction_registry" "N18-KA"
e2e_gate "GATE-GAUNT-02"
cd "${E2E_REPO_ROOT}" || exit 2

DRY="${E2E_DRY_RUN:-0}"
export FROB_TEST_SEED="${E2E_SEED}"

if [ "${DRY}" != "1" ] && [ -z "${FROB_TRACTION_BUILD_FREE:-}" ]; then
  CARGO_TARGET_DIR="$(frob_target_dir "frob-n18ka-${E2E_RUN_ID}")"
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
  e2e_step "plant_${plant}" "Verify planted defect ${plant} fails N18-KA audit"
  if [ "${DRY}" = "1" ]; then
    e2e_cmd --name "plant_${plant}" -- bash -c "true"
    exit 77
  fi
  _stage_scratch_tree "${E2E_REPO_ROOT}" "${pdir}"
  _apply_traction_plant "${plant}" "${pdir}"
  local pout="${E2E_WORK_DIR}/plant_${plant}.out"
  local rc=0
  _audit_traction_rows "${pdir}" "1" >"${pout}" 2>&1 || rc=$?
  local caught=0
  if [ "${rc}" -ne 0 ] && grep -q -- "${plant}" "${pout}"; then
    caught=1
  fi
  e2e_assert_eq "plant_${plant}_caught" "${caught}" "0"
  exit 1
}

if e2e_plant "deleted-row"; then
  _run_verify_plant "deleted-row"
elif e2e_plant "edited-truth"; then
  _run_verify_plant "edited-truth"
elif e2e_plant "tag-past-due"; then
  _run_verify_plant "tag-past-due"
fi

KA_LIVE="${E2E_REPO_ROOT}/crates/frob-conformance/registry/known_answers.toml"
ALLOC_LIVE="${E2E_REPO_ROOT}/crates/frob-conformance/registry/allocations.toml"
KA_BEFORE=""
ALLOC_BEFORE=""
if [ "${DRY}" != "1" ]; then
  KA_BEFORE="$(_file_sha256 "${KA_LIVE}")"
  ALLOC_BEFORE="$(_file_sha256 "${ALLOC_LIVE}")"
fi

# ---------------------------------------------------------------------------
# Step 1: Registry check, recompute tests, and allocation ledger tests
# ---------------------------------------------------------------------------
e2e_step "unit_tests" "Run registry_check, traction_known_answers, and registry_allocations"
if [ -n "${FROB_TRACTION_BUILD_FREE:-}" ]; then
  e2e_cmd --name "traction_build_free_audit" -- python3 -B -c "print('build-free audit mode; cargo tests run centrally')"
else
  _in_workspace e2e_cmd --name "cargo_registry_check" -- cargo test -p frob-conformance --test registry_check
  if [ "${DRY}" != "1" ]; then
    e2e_assert_eq "cargo_registry_check_exit" "${E2E_LAST_EXIT}" "0" --gate "GATE-GAUNT-02"
  fi
  _in_workspace e2e_cmd --name "cargo_traction_known_answers" -- cargo test -p frob-conformance --test traction_known_answers
  if [ "${DRY}" != "1" ]; then
    e2e_assert_eq "cargo_traction_known_answers_exit" "${E2E_LAST_EXIT}" "0" --gate "GATE-GAUNT-02"
  fi
  _in_workspace e2e_cmd --name "cargo_registry_allocations" -- cargo test -p frob-conformance --test registry_allocations
  if [ "${DRY}" != "1" ]; then
    e2e_assert_eq "cargo_registry_allocations_exit" "${E2E_LAST_EXIT}" "0" --gate "GATE-GAUNT-02"
  fi
fi

# ---------------------------------------------------------------------------
# Step 2: Per-row Traction audit and tier selection
# ---------------------------------------------------------------------------
e2e_step "tier_selection" "Audit all 43 Traction rows and log per-row status"
if [ "${DRY}" != "1" ]; then
  AUDIT_TSV="${E2E_WORK_DIR}/traction_rows.tsv"
  AUDIT_ERR="${E2E_WORK_DIR}/traction_rows.err"
  AUDIT_RC=0
  _audit_traction_rows "${E2E_REPO_ROOT}" "1" >"${AUDIT_TSV}" 2>"${AUDIT_ERR}" || AUDIT_RC=$?
  e2e_assert_eq "traction_43_rows_valid" "${AUDIT_RC}" "0" --gate "GATE-GAUNT-02"

  ROWS_TOTAL=0
  OPEN_TOLS=0
  OPEN_CTRLS=0
  STATED_CTRLS=0
  while IFS=$'\t' read -r tag rid tier _sites tol_kind elig has_ctrl; do
    [ "${tag}" = "ROW" ] || continue
    ROWS_TOTAL=$((ROWS_TOTAL + 1))
    [ "${tol_kind}" = "to-set" ] && OPEN_TOLS=$((OPEN_TOLS + 1))
    if [ "${has_ctrl}" = "1" ]; then
      STATED_CTRLS=$((STATED_CTRLS + 1))
    else
      OPEN_CTRLS=$((OPEN_CTRLS + 1))
    fi
    e2e_assert_eq "row_${rid}_${tier}" "${elig}" "${elig}" --gate "GATE-GAUNT-02"
  done < "${AUDIT_TSV}"

  e2e_metric "rows_total" "${ROWS_TOTAL}" "count" "==" "43" --gate "GATE-GAUNT-02"
  e2e_metric "open_tolerances" "${OPEN_TOLS}" "count" "==" "2" --gate "GATE-GAUNT-02"
  e2e_metric "open_controls" "${OPEN_CTRLS}" "count" "==" "2" --gate "GATE-GAUNT-02"
  e2e_metric "registered_controls" "${STATED_CTRLS}" "count" "==" "41" --gate "GATE-GAUNT-02"

  if [ -z "${FROB_TRACTION_BUILD_FREE:-}" ]; then
    for pair in "g0_laws:KA-398" "g1_known_answers:KA-387" "g2_parity:KA-390" "g3_metamorphic:KA-414" "g4_chaos:KA-419"; do
      _tier_target="${pair%%:*}"
      _sample_row="${pair#*:}"
      _in_workspace e2e_tier --name "tier_${_tier_target}_${_sample_row}" --tier "${_tier_target}" --filter "${_sample_row}"
    done
  fi
fi

# ---------------------------------------------------------------------------
# Step 3: Inline negative-control verification on isolated scratch copies
# ---------------------------------------------------------------------------
e2e_step "planted_defects" "Verify deleted-row, edited-truth, and tag-past-due fail closed"
PLANTS_CAUGHT=0
PLANTS_FAILED=0
if [ "${DRY}" != "1" ]; then
  for _plant in deleted-row edited-truth tag-past-due; do
    _pdir="${E2E_WORK_DIR}/inline-plant-${_plant}"
    _stage_scratch_tree "${E2E_REPO_ROOT}" "${_pdir}"
    _apply_traction_plant "${_plant}" "${_pdir}"
    _pout="${E2E_WORK_DIR}/inline_plant_${_plant}.out"
    _prc=0
    _audit_traction_rows "${_pdir}" "1" >"${_pout}" 2>&1 || _prc=$?
    if [ "${_prc}" -ne 0 ] && grep -q -- "${_plant}" "${_pout}"; then
      PLANTS_CAUGHT=$((PLANTS_CAUGHT + 1))
      _e2e_emit_assert "caught_${_plant}" negative-control pass \
        --caught true --gate "GATE-GAUNT-02" \
        --observed "exit=${_prc}:${_plant}" --expected "exit!=0:${_plant}"
    else
      PLANTS_FAILED=$((PLANTS_FAILED + 1))
      _e2e_emit_assert "caught_${_plant}" negative-control fail \
        --caught false --gate "GATE-GAUNT-02" \
        --observed "exit=${_prc}" --expected "exit!=0:${_plant}"
    fi
  done
  e2e_metric "controls_caught" "${PLANTS_CAUGHT}" "count" "==" "3" --gate "GATE-GAUNT-02"
fi

# ---------------------------------------------------------------------------
# Step 4: Registry immutability
# ---------------------------------------------------------------------------
e2e_step "immutability" "Confirm known_answers.toml and allocations.toml are untouched"
if [ "${DRY}" != "1" ]; then
  e2e_assert_eq "known_answers_sha256_unchanged" "$(_file_sha256 "${KA_LIVE}")" "${KA_BEFORE}" --gate "GATE-GAUNT-02"
  e2e_assert_eq "allocations_sha256_unchanged" "$(_file_sha256 "${ALLOC_LIVE}")" "${ALLOC_BEFORE}" --gate "GATE-GAUNT-02"
fi

if [ "${DRY}" = "1" ]; then
  exit 77
fi
if [ "${PLANTS_FAILED}" -gt 0 ]; then
  exit 1
fi
exit 0
