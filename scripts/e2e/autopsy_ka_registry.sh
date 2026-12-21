#!/usr/bin/env bash
# e2e: bead=N27-KA milestone=M2 labels=autopsy,registry gates= seed=0 timeout_s=1800 needs=cpu plants=deleted-control,private-file,duplicate-related,edited-derived
#
# End-to-end verification of the Autopsy known-answer registry (N27-KA, KA-670..=KA-679,
# 2 lane rows under the N27-KA allocation block, 8 related rows, and Part-3 derived values).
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
    "crates/frob-conformance/registry/controls.toml",
    "crates/frob-conformance/registry/coverage_plan_time.toml",
    "registries/gates.toml",
]:
    s = src / rel
    if s.is_file():
        d = dst / rel
        d.parent.mkdir(parents=True, exist_ok=True)
        shutil.copy2(s, d)
PY
}

_apply_n27_ka_plant() {
  local plant="$1" root="$2"
  python3 -B - "${plant}" "${root}" <<'PY'
import pathlib, sys
plant, root = sys.argv[1], pathlib.Path(sys.argv[2])
ka_p = root / "crates/frob-conformance/registry/known_answers.toml"
raw = ka_p.read_text(encoding="utf-8")
if plant == "deleted-control":
    s = raw.index('id = "KA-674"')
    cs = raw.index('control = { text = "', s)
    ce = raw.index('", nc', cs)
    ka_p.write_text(raw[:cs] + 'control = { text = "' + raw[ce:], encoding="utf-8")
elif plant == "private-file":
    bad = root / "crates/frob-conformance/registry/known_answers/autopsy.toml"
    bad.parent.mkdir(parents=True, exist_ok=True)
    bad.write_text('schema = "frob.gauntlet.known-answers/1"\n', encoding="utf-8")
elif plant == "duplicate-related":
    s = raw.index('[[ka]]\nid = "KA-146"')
    nxt = raw.index('\n[[ka]]\n', s + 1)
    ka_p.write_text(raw + "\n" + raw[s:nxt] + "\n", encoding="utf-8")
elif plant == "edited-derived":
    s = raw.index('id = "KA-675"')
    nxt = raw.index('\n[[ka]]\n', s + 1)
    ka_p.write_text(raw[:s] + raw[s:nxt].replace("37.95", "37.96", 1) + raw[nxt:], encoding="utf-8")
else:
    raise SystemExit(f"unknown plant: {plant}")
PY
}

_audit_n27_ka_rows() {
  local root="$1"
  python3 -B - "${root}" <<'PY'
from collections import Counter
from fractions import Fraction
import math, pathlib, sys, tomllib

root = pathlib.Path(sys.argv[1])
errors = []

if (root / "crates/frob-conformance/registry/known_answers/autopsy.toml").exists():
    errors.append("private-file: forbidden second file registry/known_answers/autopsy.toml exists")

registry = root / "crates/frob-conformance/registry"
ka_rows = tomllib.loads((registry / "known_answers.toml").read_text(encoding="utf-8"))["ka"]
alloc_blocks = tomllib.loads((registry / "allocations.toml").read_text(encoding="utf-8"))["block"]
gates = {g["id"] for g in tomllib.loads((root / "registries/gates.toml").read_text(encoding="utf-8"))["gate"]}

id_counts = Counter(r["id"] for r in ka_rows if r.get("id"))
for rid, cnt in id_counts.items():
    if cnt > 1:
        errors.append(f"duplicate-related: duplicate KA identifier `{rid}` ({cnt} occurrences)")

by_id = {r["id"]: r for r in ka_rows if r.get("id")}
by_slug = {r["slug"]: r for r in ka_rows if r.get("slug")}

n27_blks = [b for b in alloc_blocks if b["registry"] == "ka" and b["owner"] == "N27-KA"]
if len(n27_blks) != 1:
    errors.append(f"missing N27-KA allocation block (found {len(n27_blks)})")
    blk = None
else:
    blk = n27_blks[0]
    if blk.get("count") != 2:
        errors.append(f"N27-KA block count={blk.get('count')}, expected 2")

m2_due = {"KA-671", "KA-676", "KA-677", "KA-678"}
numbered_ids = [f"KA-{n}" for n in range(670, 680)]
lane_keys = []
if blk is not None:
    if "first" in blk and "last" in blk:
        lane_keys = [f"KA-{n:03d}" for n in range(blk["first"], blk["last"] + 1)]
    else:
        lane_keys = list(blk.get("tags", []))
    print(f"BLOCK\t{blk.get('first', '-')}\t{blk.get('last', '-')}\t{blk.get('status', '')}\t{blk.get('count', 0)}")

to_set_count = 0
for key in numbered_ids + lane_keys:
    row = by_id.get(key) or by_slug.get(key)
    if row is None:
        errors.append(f"missing Autopsy row `{key}`")
        continue
    if row.get("owner") not in gates:
        errors.append(f"{key}: unknown owner gate `{row.get('owner')}`")
    ct = str((row.get("control") or {}).get("text", "")).strip()
    if not ct or ct.lower().startswith("none stated"):
        errors.append(f"deleted-control: {key} has empty or missing control text")
    if (row.get("tolerance") or {}).get("kind") == "to-set":
        to_set_count += 1
        errors.append(f"{key}: unexpected to-set tolerance")
    exp_due = "M2" if key in m2_due else "M3"
    if row.get("due") != exp_due:
        errors.append(f"{key}: due={row.get('due')}, expected {exp_due}")
    dp = root / row.get("derivation", "")
    missing = []
    if not dp.is_file() or key not in dp.read_text(encoding="utf-8"):
        missing.append("derivation")
    if not (row.get("control") or {}).get("nc"):
        missing.append("control")
    elig = "obligation:" + "+".join(missing) if missing else "eligible"
    kind = "numbered" if key in numbered_ids else "lane"
    print(f"ROW\t{key}\t{kind}\t{row.get('tier','')}\t{row.get('due','')}\t{elig}")

related_ids = ["KA-145", "KA-146", "KA-147", "KA-148", "KA-716", "KA-717", "KA-718", "KA-802"]
related_found = 0
for rid in related_ids:
    if rid not in by_id:
        errors.append(f"missing related row {rid}")
    else:
        related_found += 1
print(f"RELATED\t{related_found}\t{to_set_count}")

# Part-3 derived value verification against KA-675 stored truth.
t_trip = 60.0 * math.log(192.0 / 102.0)
peak_16 = 25.0 + 108.0 * (1.0 - math.exp(-0.75))
assert f"{t_trip:.2f}" == "37.95"
assert f"{peak_16:.1f}" == "82.0"
assert Fraction(164, 200) - Fraction(12, 200) == Fraction(76, 100)
assert Fraction(38, 200) - Fraction(12, 200) == Fraction(13, 100)
assert Fraction(1, 1) - Fraction(1, 1) - Fraction(3, 8) + Fraction(2, 64) == Fraction(-11, 32)
ka675 = by_id.get("KA-675")
if ka675 is not None:
    truth_val = str((ka675.get("truth") or {}).get("value", ""))
    if "37.95" not in truth_val or "82.0" not in truth_val:
        errors.append(f"edited-derived: KA-675 truth `{truth_val}` disagrees with recomputed 37.95 s / 82.0 C")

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

e2e_init "autopsy_ka_registry" "N27-KA"
cd "${E2E_REPO_ROOT}" || exit 2

DRY="${E2E_DRY_RUN:-0}"
export FROB_TEST_SEED="${E2E_SEED}"

if [ "${DRY}" != "1" ] && [ -z "${FROB_N27_KA_BUILD_FREE:-}" ]; then
  CARGO_TARGET_DIR="$(frob_target_dir "frob-n27ka-${E2E_RUN_ID}")"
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
  e2e_step "plant_${plant}" "Verify planted defect ${plant} fails N27-KA audit"
  if [ "${DRY}" = "1" ]; then
    e2e_cmd --name "plant_${plant}" -- bash -c "true"
    exit 77
  fi
  _stage_scratch_tree "${E2E_REPO_ROOT}" "${pdir}"
  _apply_n27_ka_plant "${plant}" "${pdir}"
  local pout="${E2E_WORK_DIR}/plant_${plant}.out"
  local rc=0
  _audit_n27_ka_rows "${pdir}" >"${pout}" 2>&1 || rc=$?
  local caught=0
  if [ "${rc}" -eq 1 ] && grep -q "^FAIL: ${plant}:" "${pout}"; then
    caught=1
  fi
  if [ "${caught}" != 1 ]; then
    cat "${pout}" >&2
    exit 2
  fi
  e2e_assert_eq "plant_${plant}_caught" "${caught}" "0"
  exit 1
}

for _p in deleted-control private-file duplicate-related edited-derived; do
  if e2e_plant "${_p}"; then
    _run_verify_plant "${_p}"
  fi
done

KA_LIVE="${E2E_REPO_ROOT}/crates/frob-conformance/registry/known_answers.toml"
KA_BEFORE=""
if [ "${DRY}" != "1" ]; then
  KA_BEFORE="$(_file_sha256 "${KA_LIVE}")"
fi

e2e_step "unit_and_registry" "Run registry_check and ka_autopsy_registry unit tests"
if [ -n "${FROB_N27_KA_BUILD_FREE:-}" ]; then
  e2e_cmd --name "n27_ka_build_free" -- python3 -B -c "print('build-free N27-KA audit mode; cargo tests run centrally')"
else
  for target in registry_check ka_autopsy_registry; do
    _in_workspace e2e_cmd --name "cargo_${target}" -- cargo test -p frob-conformance --test "${target}" -- --format=pretty
    if [ "${DRY}" != "1" ]; then
      e2e_assert_eq "cargo_${target}_exit" "${E2E_LAST_EXIT}" "0"
      passed="$(awk '/^test result: ok\. [0-9]+ passed; 0 failed;/ {n+=$4} END{print n+0}' "${E2E_LAST_STDOUT}")"
      minimum=1
      if [ "${target}" = ka_autopsy_registry ]; then minimum=9; fi
      e2e_metric "${target}_passed" "${passed}" count '>=' "${minimum}"
      [ "${E2E_LAST_EXIT}" = 0 ] && [ "${passed}" -ge "${minimum}" ] || exit 1
    fi
  done
fi

e2e_step "row_audit" "Audit 10 numbered Autopsy KA rows, 2 lane rows, 8 related rows, and derived values"
if [ "${DRY}" != "1" ]; then
  AUDIT_TSV="${E2E_WORK_DIR}/n27_ka_rows.tsv"
  AUDIT_ERR="${E2E_WORK_DIR}/n27_ka_rows.err"
  AUDIT_RC=0
  _audit_n27_ka_rows "${E2E_REPO_ROOT}" >"${AUDIT_TSV}" 2>"${AUDIT_ERR}" || AUDIT_RC=$?
  if [ "${AUDIT_RC}" != "0" ]; then
    cat "${AUDIT_ERR}" >&2
    e2e_assert_eq "n27_ka_rows_valid" "$(head -n 1 "${AUDIT_ERR}") (${AUDIT_ERR})" "valid Autopsy rows"
    exit 1
  fi
  e2e_assert_eq "n27_ka_rows_valid" "${AUDIT_RC}" "0"

  NUMBERED_TOTAL=0
  LANE_TOTAL=0
  RELATED_TOTAL=0
  TO_SET_TOTAL=0
  BLOCK_FIRST="-"
  BLOCK_LAST="-"
  BLOCK_STATUS=""
  while IFS=$'\t' read -r tag f1 f2 f3 f4 f5; do
    case "${tag}" in
      BLOCK)
        BLOCK_FIRST="${f1}"
        BLOCK_LAST="${f2}"
        BLOCK_STATUS="${f3}"
        e2e_metric "lane_block_count" "${f4}" count "==" "2"
        ;;
      ROW)
        if [ "${f2}" = "numbered" ]; then
          NUMBERED_TOTAL=$((NUMBERED_TOTAL + 1))
        else
          LANE_TOTAL=$((LANE_TOTAL + 1))
        fi
        e2e_metric "row_${f1}_${f3}_${f4}_${f5}" 1 count --observe
        ;;
      RELATED)
        RELATED_TOTAL="${f1}"
        TO_SET_TOTAL="${f2}"
        ;;
    esac
  done < "${AUDIT_TSV}"
  e2e_metric "numbered_rows" "${NUMBERED_TOTAL}" count "==" "10"
  e2e_metric "lane_rows" "${LANE_TOTAL}" count "==" "2"
  e2e_metric "related_rows" "${RELATED_TOTAL}" count "==" "8"
  e2e_metric "to_set_rows" "${TO_SET_TOTAL}" count "==" "0"
  e2e_metric "block_${BLOCK_STATUS}_${BLOCK_FIRST}_${BLOCK_LAST}" 1 count --observe
  e2e_assert_eq "known_answers_digest_len" "${#KA_BEFORE}" "64"
fi

e2e_step "planted_defects" "Verify all 4 planted Autopsy KA defects fail closed on scratch"
PLANTS_CAUGHT=0
PLANTS_FAILED=0
if [ "${DRY}" != "1" ]; then
  for _plant in deleted-control private-file duplicate-related edited-derived; do
    _pdir="${E2E_WORK_DIR}/inline-plant-${_plant}"
    _stage_scratch_tree "${E2E_REPO_ROOT}" "${_pdir}"
    _apply_n27_ka_plant "${_plant}" "${_pdir}"
    _pout="${E2E_WORK_DIR}/inline_plant_${_plant}.out"
    _prc=0
    _audit_n27_ka_rows "${_pdir}" >"${_pout}" 2>&1 || _prc=$?
    if [ "${_prc}" -eq 1 ] && grep -q "^FAIL: ${_plant}:" "${_pout}"; then
      PLANTS_CAUGHT=$((PLANTS_CAUGHT + 1))
      _e2e_emit_assert "caught_${_plant}" negative-control pass \
        --caught true --observed "exit=${_prc}:${_plant}" --expected "exit=1:${_plant}"
    else
      PLANTS_FAILED=$((PLANTS_FAILED + 1))
      cat "${_pout}" >&2
      _e2e_emit_assert "caught_${_plant}" negative-control fail \
        --caught false --observed "exit=${_prc} (${_pout})" --expected "exit=1:${_plant}"
    fi
  done
  e2e_metric "plants_caught" "${PLANTS_CAUGHT}" count "==" "4"
  e2e_assert_eq "registry_untouched" "$(_file_sha256 "${KA_LIVE}")" "${KA_BEFORE}"
fi

if [ "${DRY}" = "1" ]; then
  exit 77
fi
[ "${PLANTS_FAILED}" -eq 0 ]
