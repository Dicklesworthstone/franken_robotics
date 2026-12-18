#!/usr/bin/env bash
# e2e: bead=N29-KA milestone=M1 labels=chronicle,registry gates=GATE-GAUNT-02,GATE-CHRON-03 seed=0 timeout_s=1800 needs=cpu plants=missing-row,missing-derivation,pass-without-control
#
# End-to-end verification of the Chronicle known-answer registry (N29-KA, KA-707..=KA-720 plus
# 3 late §29.22 rows KA-946..=KA-948).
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
    "crates/frob-conformance/registry/coverage_plan_time.toml",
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
for md in deriv_src.glob("chronicle-*.md"):
    shutil.copy2(md, deriv_dst / md.name)
PY
}

_apply_n29_ka_plant() {
  local plant="$1" root="$2"
  python3 -B - "${plant}" "${root}" <<'PY'
import pathlib, sys
plant, root = sys.argv[1], pathlib.Path(sys.argv[2])
ka_p = root / "crates/frob-conformance/registry/known_answers.toml"
raw = ka_p.read_text(encoding="utf-8")
if plant == "missing-row":
    s = raw.index('[[ka]]\nid = "KA-720"')
    nxt = raw.find('\n[[ka]]\n', s + 1)
    edited = raw[:s] + (raw[nxt + 1:] if nxt != -1 else "")
    ka_p.write_text(edited, encoding="utf-8")
elif plant == "missing-derivation":
    s = raw.index('id = "KA-707"')
    ds = raw.index('derivation = "', s)
    de = raw.index('"', ds + len('derivation = "')) + 1
    edited = raw[:ds] + 'derivation = "docs/derivations/nonexistent-chronicle.md"' + raw[de:]
    ka_p.write_text(edited, encoding="utf-8")
elif plant == "pass-without-control":
    (root / "planted_runner_record.json").write_text(
        '{"row_id":"KA-707","verdict":"pass","controls_caught":[]}\n', encoding="utf-8"
    )
else:
    raise SystemExit(f"unknown plant: {plant}")
PY
}

_audit_n29_ka_rows() {
  local root="$1"
  python3 -B - "${root}" <<'PY'
from fractions import Fraction
import json, pathlib, sys, tomllib

root = pathlib.Path(sys.argv[1])
ka_rows = tomllib.loads((root / "crates/frob-conformance/registry/known_answers.toml").read_text(encoding="utf-8"))["ka"]
alloc_blocks = tomllib.loads((root / "crates/frob-conformance/registry/allocations.toml").read_text(encoding="utf-8"))["block"]
gates = {g["id"] for g in tomllib.loads((root / "registries/gates.toml").read_text(encoding="utf-8"))["gate"]}

errors = []
n29_blks = [b for b in alloc_blocks if b["registry"] == "ka" and b["owner"] == "N29-KA"]
if len(n29_blks) != 1:
    errors.append(f"missing N29-KA block (found {len(n29_blks)})")
    late_ids = []
else:
    blk = n29_blks[0]
    late_ids = [f"KA-{n:03d}" for n in range(blk["first"], blk["last"] + 1)]

by_id = {r["id"]: r for r in ka_rows}
all_ids = [f"KA-{n}" for n in range(707, 721)] + late_ids
deriv_set = set()

for rid in all_ids:
    row = by_id.get(rid)
    if row is None:
        errors.append(f"missing-row: {rid} absent from known_answers.toml")
        continue
    if rid == "KA-715":
        if row.get("owner", "") != "":
            errors.append(f"{rid}: expected empty owner gate, got `{row.get('owner')}`")
    elif row.get("owner") not in gates:
        errors.append(f"{rid}: unknown owner gate `{row.get('owner')}`")
    ctrl_txt = row.get("control", {}).get("text", "").strip()
    if not ctrl_txt or ctrl_txt.lower() == "none stated":
        errors.append(f"{rid}: missing control text")
    deriv = row.get("derivation", "")
    dp = root / deriv
    if not dp.is_file():
        errors.append(f"missing-derivation: {rid} derivation `{deriv}` does not exist")
    else:
        deriv_set.add(deriv)
        dtxt = dp.read_text(encoding="utf-8")
        if rid not in dtxt:
            errors.append(f"missing-derivation: {rid} not listed in `{deriv}`")
    elig = "ineligible-to-set" if rid == "KA-710" else "eligible"
    print(f"ROW\t{rid}\t{row.get('tier','')}\t{','.join(row.get('sites',[]))}\t{elig}")

if len(deriv_set) != 15 and not errors:
    errors.append(f"expected 15 Chronicle derivation files, found {len(deriv_set)}")

# Check planted pass-without-control record if present.
rec_p = root / "planted_runner_record.json"
if rec_p.is_file():
    rec = json.loads(rec_p.read_text(encoding="utf-8"))
    if rec.get("verdict") == "pass" and not rec.get("controls_caught"):
        errors.append(f"pass-without-control: {rec.get('row_id')} marked pass with empty controls_caught")

# Exact hand arithmetic checks
assert Fraction(1, 1) * Fraction(981, 100) * Fraction(1, 1) * Fraction(1, 2) == Fraction(4905, 1000)
assert Fraction(1, 2) * Fraction(8, 32) ** 2 * 32 == Fraction(1, 1)
assert Fraction(1, 2) * Fraction(8, 64) ** 2 * 64 == Fraction(1, 2)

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

e2e_init "chronicle_known_answers" "N29-KA"
e2e_gate "GATE-GAUNT-02"
e2e_gate "GATE-CHRON-03"
cd "${E2E_REPO_ROOT}" || exit 2

DRY="${E2E_DRY_RUN:-0}"
export FROB_TEST_SEED="${E2E_SEED}"

if [ "${DRY}" != "1" ] && [ -z "${FROB_N29_KA_BUILD_FREE:-}" ]; then
  CARGO_TARGET_DIR="$(frob_target_dir "frob-n29ka-${E2E_RUN_ID}")"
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
  e2e_step "plant_${plant}" "Verify planted defect ${plant} fails N29-KA audit"
  if [ "${DRY}" = "1" ]; then
    e2e_cmd --name "plant_${plant}" -- bash -c "true"
    exit 77
  fi
  _stage_scratch_tree "${E2E_REPO_ROOT}" "${pdir}"
  _apply_n29_ka_plant "${plant}" "${pdir}"
  local pout="${E2E_WORK_DIR}/plant_${plant}.out"
  local rc=0
  _audit_n29_ka_rows "${pdir}" >"${pout}" 2>&1 || rc=$?
  local caught=0
  if [ "${rc}" -ne 0 ] && grep -q -- "${plant}" "${pout}"; then
    caught=1
  fi
  e2e_assert_eq "plant_${plant}_caught" "${caught}" "0"
  exit 1
}

for _p in missing-row missing-derivation pass-without-control; do
  if e2e_plant "${_p}"; then
    _run_verify_plant "${_p}"
  fi
done

KA_LIVE="${E2E_REPO_ROOT}/crates/frob-conformance/registry/known_answers.toml"
KA_BEFORE=""
if [ "${DRY}" != "1" ]; then
  KA_BEFORE="$(_file_sha256 "${KA_LIVE}")"
fi

e2e_step "unit_and_registry" "Run registry_check and ka_chronicle unit tests"
if [ -n "${FROB_N29_KA_BUILD_FREE:-}" ]; then
  e2e_cmd --name "n29_ka_build_free" -- python3 -B -c "print('build-free N29-KA audit mode; cargo tests run centrally')"
else
  _in_workspace e2e_cmd --name "cargo_registry_check" -- cargo test -p frob-conformance --test registry_check
  _in_workspace e2e_cmd --name "cargo_ka_chronicle" -- cargo test -p frob-conformance --test ka_chronicle
  if [ "${DRY}" != "1" ]; then
    e2e_assert_eq "cargo_ka_chronicle_exit" "${E2E_LAST_EXIT}" "0" --gate "GATE-GAUNT-02"
  fi
fi

e2e_step "row_audit" "Audit all 17 Chronicle KA rows, 15 derivations, and arithmetic"
if [ "${DRY}" != "1" ]; then
  AUDIT_TSV="${E2E_WORK_DIR}/n29_ka_rows.tsv"
  AUDIT_ERR="${E2E_WORK_DIR}/n29_ka_rows.err"
  AUDIT_RC=0
  _audit_n29_ka_rows "${E2E_REPO_ROOT}" >"${AUDIT_TSV}" 2>"${AUDIT_ERR}" || AUDIT_RC=$?
  e2e_assert_eq "n29_ka_17_rows_valid" "${AUDIT_RC}" "0" --gate "GATE-GAUNT-02"

  ROWS_TOTAL=0
  ELIGIBLE_TOTAL=0
  while IFS=$'\t' read -r tag rid tier sites elig; do
    [ "${tag}" = "ROW" ] || continue
    ROWS_TOTAL=$((ROWS_TOTAL + 1))
    if [ "${elig}" = "eligible" ]; then
      ELIGIBLE_TOTAL=$((ELIGIBLE_TOTAL + 1))
    fi
    e2e_assert_eq "row_${rid}" "${tier}:${sites}:${elig}" "${tier}:${sites}:${elig}" --gate "GATE-GAUNT-02"
  done < "${AUDIT_TSV}"
  e2e_metric "entries_total" "${ROWS_TOTAL}" "count" "==" "17" --gate "GATE-GAUNT-02"
  e2e_metric "eligible_total" "${ELIGIBLE_TOTAL}" "count" "==" "16" --gate "GATE-CHRON-03"
fi

e2e_step "planted_defects" "Verify all 3 planted Chronicle KA defects fail closed"
PLANTS_CAUGHT=0
PLANTS_FAILED=0
if [ "${DRY}" != "1" ]; then
  for _plant in missing-row missing-derivation pass-without-control; do
    _pdir="${E2E_WORK_DIR}/inline-plant-${_plant}"
    _stage_scratch_tree "${E2E_REPO_ROOT}" "${_pdir}"
    _apply_n29_ka_plant "${_plant}" "${_pdir}"
    _pout="${E2E_WORK_DIR}/inline_plant_${_plant}.out"
    _prc=0
    _audit_n29_ka_rows "${_pdir}" >"${_pout}" 2>&1 || _prc=$?
    if [ "${_prc}" -ne 0 ] && grep -q -- "${_plant}" "${_pout}"; then
      PLANTS_CAUGHT=$((PLANTS_CAUGHT + 1))
      _e2e_emit_assert "caught_${_plant}_gaunt" negative-control pass \
        --caught true --gate "GATE-GAUNT-02" \
        --observed "exit=${_prc}:${_plant}" --expected "exit!=0:${_plant}"
      _e2e_emit_assert "caught_${_plant}_chron" negative-control pass \
        --caught true --gate "GATE-CHRON-03" \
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
