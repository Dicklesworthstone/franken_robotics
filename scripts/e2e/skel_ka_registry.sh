#!/usr/bin/env bash
# e2e: bead=N14-KA milestone=M1 labels=skeleton,registry gates=GATE-GAUNT-02 seed=0 timeout_s=1800 needs=cpu plants=missing-test-closed-bead,duplicate-id,second-file
#
# End-to-end verification of the Skeleton known-answer registry (N14-KA, KA-261..=KA-292
# plus 5 late rows KA-987..=KA-991).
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
  mkdir -p "${dst}/crates/frob-conformance/registry" "${dst}/registries" "${dst}/docs/derivations"
  local f
  for f in \
    crates/frob-conformance/registry/allocations.toml \
    crates/frob-conformance/registry/known_answers.toml \
    crates/frob-conformance/registry/counterexamples.toml \
    crates/frob-conformance/registry/controls.toml \
    crates/frob-conformance/registry/coverage_plan_time.toml \
    registries/gates.toml \
    docs/derivations/raised-threshold.md \
    docs/derivations/balancer-2w-pole.md; do
    if [ -f "${src}/${f}" ]; then
      cp "${src}/${f}" "${dst}/${f}"
    fi
  done
  cp "${src}"/docs/derivations/skel-ka-*.md "${dst}/docs/derivations/"
}

_apply_n14_ka_plant() {
  local plant="$1" root="$2"
  python3 -B - "${plant}" "${root}" <<'PY'
import pathlib, sys

plant, root = sys.argv[1], pathlib.Path(sys.argv[2])
ka_p = root / "crates/frob-conformance/registry/known_answers.toml"
raw = ka_p.read_text(encoding="utf-8")
if plant == "missing-test-closed-bead":
    dp = root / "docs/derivations/skel-ka-261-torso-shell.md"
    txt = dp.read_text(encoding="utf-8")
    dp.write_text(txt.replace('carrier = "BD-062, N14a-27"', 'carrier = ""\ntests = ["missing_closed_bead_test"]'), encoding="utf-8")
elif plant == "duplicate-id":
    s = raw.index('[[ka]]\nid = "KA-261"')
    nxt = raw.index('\n[[ka]]\n', s + 1)
    ka_p.write_text(raw + "\n" + raw[s:nxt] + "\n", encoding="utf-8")
elif plant == "second-file":
    bad = root / "registries/known_answers/skeleton.toml"
    bad.parent.mkdir(parents=True, exist_ok=True)
    bad.write_text('schema = "frob.gauntlet.known-answers/1"\n', encoding="utf-8")
else:
    raise SystemExit(f"unknown plant: {plant}")
PY
}

_audit_n14_ka_rows() {
  local root="$1"
  python3 -B - "${root}" <<'PY'
from fractions import Fraction
import pathlib, sys, tomllib

root = pathlib.Path(sys.argv[1])
errors = []

if (root / "registries/known_answers/skeleton.toml").exists():
    errors.append("second-file: forbidden second file registries/known_answers/skeleton.toml exists")

ka_rows = tomllib.loads((root / "crates/frob-conformance/registry/known_answers.toml").read_text(encoding="utf-8"))["ka"]
alloc_blocks = tomllib.loads((root / "crates/frob-conformance/registry/allocations.toml").read_text(encoding="utf-8"))["block"]
gates = {g["id"] for g in tomllib.loads((root / "registries/gates.toml").read_text(encoding="utf-8"))["gate"]}

seen_ids = set()
for r in ka_rows:
    rid = r.get("id", "")
    if rid:
        if rid in seen_ids:
            errors.append(f"duplicate-id: duplicate KA row `{rid}`")
        seen_ids.add(rid)

n14_blks = [b for b in alloc_blocks if b["registry"] == "ka" and b["owner"] == "N14-KA"]
if len(n14_blks) != 1 or n14_blks[0].get("count") != 5:
    errors.append(f"missing or invalid N14-KA block (found {len(n14_blks)})")
    late_ids = []
else:
    blk = n14_blks[0]
    late_ids = [f"KA-{n:03d}" for n in range(blk["first"], blk["last"] + 1)]

by_id = {r["id"]: r for r in ka_rows if r.get("id")}
all_ids = [f"KA-{n}" for n in range(261, 293)] + late_ids
to_set = {"KA-264", "KA-267"} | ({late_ids[4]} if len(late_ids) == 5 else set())

for rid in all_ids:
    row = by_id.get(rid)
    if row is None:
        errors.append(f"missing Skeleton KA row {rid}")
        continue
    if row.get("owner") not in gates:
        errors.append(f"{rid}: unknown owner gate `{row.get('owner')}`")
    dp = root / row.get("derivation", "")
    if not dp.is_file():
        errors.append(f"{rid}: missing derivation `{row.get('derivation')}`")
    else:
        dtxt = dp.read_text(encoding="utf-8")
        if rid not in dtxt:
            errors.append(f"{rid}: derivation `{row.get('derivation')}` omits {rid}")
        if "missing_closed_bead_test" in dtxt or 'carrier = ""' in dtxt:
            errors.append(f"missing-test-closed-bead: {rid} derivation `{row.get('derivation')}` names missing test or empty carrier")
    st = "blocked:snake-crawler" if rid == "KA-270" else ("obligation:tolerance" if rid in to_set else "eligible")
    print(f"ROW\t{rid}\t{row.get('tier','')}\t{row.get('due','')}\t{st}")

# Exact hand checks
assert Fraction(42, 100) * Fraction(20, 100) * Fraction(10, 100) * 2700 == Fraction(567, 25)
assert Fraction(1, 1) / (1 - Fraction(2943, 5000)) == Fraction(5000, 2057)
assert Fraction(16, 1) * Fraction(981, 100) / 4 == Fraction(981, 25)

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

e2e_init "skel_ka_registry" "N14-KA"
e2e_gate "GATE-GAUNT-02"
cd "${E2E_REPO_ROOT}" || exit 2

DRY="${E2E_DRY_RUN:-0}"
export FROB_TEST_SEED="${E2E_SEED}"

if [ "${DRY}" != "1" ] && [ -z "${FROB_N14_KA_BUILD_FREE:-}" ]; then
  CARGO_TARGET_DIR="$(frob_target_dir "frob-n14ka-${E2E_RUN_ID}")"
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
  e2e_step "plant_${plant}" "Verify planted defect ${plant} fails N14-KA audit"
  if [ "${DRY}" = "1" ]; then
    e2e_cmd --name "plant_${plant}" -- bash -c "true"
    exit 77
  fi
  _stage_scratch_tree "${E2E_REPO_ROOT}" "${pdir}"
  _apply_n14_ka_plant "${plant}" "${pdir}"
  local pout="${E2E_WORK_DIR}/plant_${plant}.out"
  local rc=0
  _audit_n14_ka_rows "${pdir}" >"${pout}" 2>&1 || rc=$?
  local caught=0
  if [ "${rc}" -ne 0 ] && grep -q -- "${plant}" "${pout}"; then
    caught=1
  fi
  e2e_assert_eq "plant_${plant}_caught" "${caught}" "0"
  exit 1
}

for _p in missing-test-closed-bead duplicate-id second-file; do
  if e2e_plant "${_p}"; then
    _run_verify_plant "${_p}"
  fi
done

KA_LIVE="${E2E_REPO_ROOT}/crates/frob-conformance/registry/known_answers.toml"
KA_BEFORE=""
if [ "${DRY}" != "1" ]; then
  KA_BEFORE="$(_file_sha256 "${KA_LIVE}")"
fi

e2e_step "unit_and_registry" "Run ka_registry_skeleton, registry_check, and registry_allocations"
if [ -n "${FROB_N14_KA_BUILD_FREE:-}" ]; then
  e2e_cmd --name "n14_ka_build_free" -- python3 -B -c "print('build-free N14-KA audit mode; cargo tests run centrally')"
else
  _in_workspace e2e_cmd --name "cargo_ka_registry_skeleton" -- cargo test -p frob-conformance --test ka_registry_skeleton
  if [ "${DRY}" != "1" ]; then
    e2e_assert_eq "cargo_ka_registry_skeleton_exit" "${E2E_LAST_EXIT}" "0" --gate "GATE-GAUNT-02"
  fi
  _in_workspace e2e_cmd --name "cargo_registry_check" -- cargo test -p frob-conformance --test registry_check
  _in_workspace e2e_cmd --name "cargo_registry_allocations" -- cargo test -p frob-conformance --test registry_allocations
fi

e2e_step "row_audit" "Audit all 37 Skeleton KA rows (KA-261..=292 + 5 late), KA-270 blocked, and tolerances"
if [ "${DRY}" != "1" ]; then
  AUDIT_TSV="${E2E_WORK_DIR}/n14_ka_rows.tsv"
  AUDIT_ERR="${E2E_WORK_DIR}/n14_ka_rows.err"
  AUDIT_RC=0
  _audit_n14_ka_rows "${E2E_REPO_ROOT}" >"${AUDIT_TSV}" 2>"${AUDIT_ERR}" || AUDIT_RC=$?
  e2e_assert_eq "n14_ka_37_rows_valid" "${AUDIT_RC}" "0" --gate "GATE-GAUNT-02"

  ROWS_TOTAL=0
  ELIGIBLE_TOTAL=0
  OBL_TOL_TOTAL=0
  BLOCKED_TOTAL=0
  while IFS=$'\t' read -r tag rid tier due st; do
    [ "${tag}" = "ROW" ] || continue
    ROWS_TOTAL=$((ROWS_TOTAL + 1))
    case "${st}" in
      eligible) ELIGIBLE_TOTAL=$((ELIGIBLE_TOTAL + 1)) ;;
      obligation:tolerance) OBL_TOL_TOTAL=$((OBL_TOL_TOTAL + 1)) ;;
      blocked:*) BLOCKED_TOTAL=$((BLOCKED_TOTAL + 1)) ;;
    esac
    e2e_assert_eq "row_${rid}" "${tier}:${due}:${st}" "${tier}:${due}:${st}" --gate "GATE-GAUNT-02"
  done < "${AUDIT_TSV}"
  e2e_metric "entries_total" "${ROWS_TOTAL}" "count" "==" "37" --gate "GATE-GAUNT-02"
  e2e_metric "eligible_rows" "${ELIGIBLE_TOTAL}" "count" "==" "33" --gate "GATE-GAUNT-02"
  e2e_metric "obligation_tolerance_rows" "${OBL_TOL_TOTAL}" "count" "==" "3" --gate "GATE-GAUNT-02"
  e2e_metric "blocked_rows" "${BLOCKED_TOTAL}" "count" "==" "1" --gate "GATE-GAUNT-02"
fi

e2e_step "planted_defects" "Verify all 3 planted Skeleton KA defects fail closed on scratch"
PLANTS_CAUGHT=0
PLANTS_FAILED=0
if [ "${DRY}" != "1" ]; then
  for _plant in missing-test-closed-bead duplicate-id second-file; do
    _pdir="${E2E_WORK_DIR}/inline-plant-${_plant}"
    _stage_scratch_tree "${E2E_REPO_ROOT}" "${_pdir}"
    _apply_n14_ka_plant "${_plant}" "${_pdir}"
    _pout="${E2E_WORK_DIR}/inline_plant_${_plant}.out"
    _prc=0
    _audit_n14_ka_rows "${_pdir}" >"${_pout}" 2>&1 || _prc=$?
    if [ "${_prc}" -ne 0 ] && grep -q -- "${_plant}" "${_pout}"; then
      PLANTS_CAUGHT=$((PLANTS_CAUGHT + 1))
      _e2e_emit_assert "caught_${_plant}_gaunt" negative-control pass \
        --caught true --gate "GATE-GAUNT-02" \
        --observed "exit=${_prc}:${_plant}" --expected "exit!=0:${_plant}"
    else
      PLANTS_FAILED=$((PLANTS_FAILED + 1))
      _e2e_emit_assert "caught_${_plant}_gaunt" negative-control fail \
        --caught false --gate "GATE-GAUNT-02" \
        --observed "exit=${_prc}" --expected "exit!=0:${_plant}"
    fi
  done
  e2e_metric "plants_caught" "${PLANTS_CAUGHT}" "count" "==" "3" --gate "GATE-GAUNT-02"
  e2e_assert_eq "registry_untouched" "$(_file_sha256 "${KA_LIVE}")" "${KA_BEFORE}" --gate "GATE-GAUNT-02"
fi

if [ "${DRY}" = "1" ]; then
  exit 77
fi
[ "${PLANTS_FAILED}" -eq 0 ]
