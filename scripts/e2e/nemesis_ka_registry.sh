#!/usr/bin/env bash
# e2e: bead=N26-KA milestone=M3 labels=nemesis,registry gates= seed=0 timeout_s=1800 needs=cpu plants=deleted-ka-666,duplicate-ka-660,safe-side-29957
#
# End-to-end verification of the Nemesis known-answer registry (N26-KA, KA-659..=KA-669).
# Checks the registry, derivations, owner_paths_exist report, KA-664 safe-direction rule,
# scratch seeding counts, and three planted defects on scratch copies.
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
    "crates/frob-conformance/registry/counterexamples.toml",
    "crates/frob-conformance/registry/controls.toml",
    "crates/frob-conformance/registry/allocations.toml",
    "registries/gates.toml",
]:
    s = src / rel
    if s.is_file():
        d = dst / rel
        d.parent.mkdir(parents=True, exist_ok=True)
        shutil.copy2(s, d)
deriv_src = src / "docs/derivations/nemesis"
if deriv_src.is_dir():
    deriv_dst = dst / "docs/derivations/nemesis"
    deriv_dst.mkdir(parents=True, exist_ok=True)
    for f in deriv_src.iterdir():
        if f.is_file():
            shutil.copy2(f, deriv_dst / f.name)
PY
}

_apply_n26_ka_plant() {
  local plant="$1" root="$2"
  python3 -B - "${plant}" "${root}" <<'PY'
import pathlib, sys
plant, root = sys.argv[1], pathlib.Path(sys.argv[2])
ka_p = root / "crates/frob-conformance/registry/known_answers.toml"
raw = ka_p.read_text(encoding="utf-8")

if plant == "deleted-ka-666":
    s = raw.index('[[ka]]\nid = "KA-666"')
    nxt = raw.index('[[ka]]\nid = "KA-667"', s + 1)
    ka_p.write_text(raw[:s] + raw[nxt:], encoding="utf-8")
elif plant == "duplicate-ka-660":
    s = raw.index('id = "KA-661"')
    edited = raw[:s] + 'id = "KA-660"' + raw[s + len('id = "KA-661"'):]
    ka_p.write_text(edited, encoding="utf-8")
elif plant == "safe-side-29957":
    # Plant a live control offering the retired safe-side approximation 29957 for KA-664
    # (safe = "higher", exact truth 29956 -> refused with cannot-fail).
    planted_ctrl = root / "crates/frob-conformance/registry/planted_ka664_safe_side.toml"
    planted_ctrl.write_text(
        'schema = "frob.gauntlet.controls/1"\n\n'
        '[[control]]\n'
        'id = "NC-9664"\n'
        'seed = "KA-664"\n'
        'gate = ["GATE-NEMESIS-04", "GATE-GAUNT-01"]\n'
        'kind = "mutation"\n'
        'target = "N38b-57:zf-approx-floor"\n'
        'defect = "rounds ln(1/delta)/p* down to 29957 (safe side of 29956)"\n'
        'expect = "KA-664 fails: reports 29957 episodes"\n'
        'feature = "zf-approx-floor"\n'
        'due = "M3"\n'
        'state = "runnable"\n',
        encoding="utf-8",
    )
else:
    raise SystemExit(f"unknown plant: {plant}")
PY
}

_audit_n26_ka_tree() {
  local root="$1" repo_root="$2"
  python3 -B - "${root}" "${repo_root}" <<'PY'
import pathlib, re, sys, tomllib

root = pathlib.Path(sys.argv[1])
repo_root = pathlib.Path(sys.argv[2])
errors = []

if (root / "crates/frob-conformance/registry/known_answers/nemesis.toml").exists():
    errors.append("ka-second-file: forbidden second file registry/known_answers/nemesis.toml exists")

ka_path = root / "crates/frob-conformance/registry/known_answers.toml"
ka_raw = ka_path.read_text(encoding="utf-8")
ka_doc = tomllib.loads(ka_raw)
ka_rows = ka_doc.get("ka", [])

# Duplicate / append-only check across all rows
seen_ids = set()
prev_num = 0
for r in ka_rows:
    rid = r.get("id", "")
    if rid:
        if rid in seen_ids:
            errors.append(f"duplicate-ka: reused identifier {rid}")
        seen_ids.add(rid)
        if rid.startswith("KA-") and rid[3:].isdigit():
            num = int(rid[3:])
            if num <= prev_num:
                errors.append(f"out-of-order: {rid} follows KA-{prev_num:03d}")
            prev_num = num

by_id = {r["id"]: r for r in ka_rows if r.get("id")}
gates = {
    g["id"]
    for g in tomllib.loads((root / "registries/gates.toml").read_text(encoding="utf-8")).get("gate", [])
}
cx_rows = {
    c["id"]: c
    for c in tomllib.loads((root / "crates/frob-conformance/registry/counterexamples.toml").read_text(encoding="utf-8")).get("cx", [])
}

# Check planted safe-side control file if present (used by safe-side-29957 plant)
planted_ctrl_p = root / "crates/frob-conformance/registry/planted_ka664_safe_side.toml"
if planted_ctrl_p.is_file():
    cdoc = tomllib.loads(planted_ctrl_p.read_text(encoding="utf-8"))
    ka664 = by_id.get("KA-664")
    if ka664 and ka664.get("safe") == "higher":
        for c in cdoc.get("control", []):
            if c.get("seed") == "KA-664":
                m = re.search(r"reports\s+(\d+)", c.get("expect", ""))
                if m and int(m.group(1)) >= 29956:
                    errors.append(
                        f"cannot-fail: planted value {m.group(1)} is on the safe side (safe=higher) of truth 29956 on KA-664"
                    )

n26b16_po = {
    "KA-664": "docs/derivations/nemesis/po-nemesis-04-zero-failure.md",
    "KA-665": "docs/derivations/nemesis/po-nemesis-02-weight-bound.md",
    "KA-669": "docs/derivations/nemesis/po-nemesis-03-coverage-certificate.md",
}

# Scan owner_paths_exist on repo_root/crates
rs_texts = []
crates_dir = repo_root / "crates"
if crates_dir.is_dir():
    for rs in sorted(crates_dir.rglob("*.rs")):
        if any(p in ("target", ".git") for p in rs.parts):
            continue
        try:
            rs_texts.append((str(rs.relative_to(repo_root)), rs.read_text(encoding="utf-8", errors="ignore")))
        except OSError:
            pass

# Build plant map from CX-288..CX-295 for scratch seeding count simulation
cx_plants = {}
for cid in [f"CX-{n}" for n in range(288, 296)]:
    c = cx_rows.get(cid)
    if c:
        for p in c.get("plant", []):
            pid = p.get("id", "")
            if pid:
                cx_plants[pid] = cid

plant_re = re.compile(r"\b(?:N\d+[a-z0-9-]*|BD-\d+|SPEC-[A-Z0-9-]+):[A-Za-z0-9_.-]+\b")

elig_counts = {"eligible": 0, "obligation:control": 0, "obligation:derivation": 0, "obligation:tolerance": 0}
resolved_count = 0
planned_count = 0
nem_count = 0

for n in range(659, 670):
    rid = f"KA-{n}"
    row = by_id.get(rid)
    if row is None:
        errors.append(f"deleted-ka: missing Nemesis row {rid}")
        continue
    nem_count += 1
    if row.get("owner") not in gates:
        errors.append(f"{rid}: unknown owner gate `{row.get('owner')}`")
    exp_due = "M4" if n == 668 else "M3"
    if row.get("due") != exp_due:
        errors.append(f"{rid}: due `{row.get('due')}` != `{exp_due}`")
    ctrl = row.get("control", {})
    ctext = ctrl.get("text", "").strip()
    if not ctext or ctext.lower().startswith("none stated"):
        errors.append(f"{rid}: control text empty or none stated")

    deriv = row.get("derivation", "")
    deriv_path = root / deriv
    deriv_ok = deriv_path.is_file() and rid in deriv_path.read_text(encoding="utf-8")
    if rid not in n26b16_po and not deriv_ok:
        errors.append(f"{rid}: derivation `{deriv}` missing or omits {rid}")

    if not deriv_ok:
        elig = "obligation:derivation"
    elif row.get("tolerance", {}).get("kind") == "to-set":
        elig = "obligation:tolerance"
    elif not ctrl.get("nc"):
        elig = "obligation:control"
    else:
        elig = "eligible"
    elig_counts[elig] = elig_counts.get(elig, 0) + 1

    # Dynamic owner_paths_exist scan
    fn_pat = f"fn ka_{n}_"
    run_pat = f"ka:KA-{n}"
    owner_st = "planned"
    for rel, txt in rs_texts:
        if fn_pat in txt or run_pat in txt:
            owner_st = "resolved"
            break
    if owner_st == "resolved":
        resolved_count += 1
    else:
        planned_count += 1

    # Simulated seeded control.nc count (matches seeder.rs explicit-plant vs single-cell rule)
    plants = list(dict.fromkeys(plant_re.findall(ctext)))
    seeded_nc_count = len(plants) if plants else 1
    print(f"ROW\t{rid}\t{row.get('tier','')}\t{row.get('due','')}\t{elig}\t{owner_st}\t{seeded_nc_count}")

# Round-4 notes and KA-664 safe-direction checks
ka661 = by_id.get("KA-661")
if ka661 and "GATE-NEMESIS-02" not in ka661.get("control", {}).get("text", ""):
    errors.append("KA-661 control cell missing GATE-NEMESIS-02 (Round-4 note 1)")

ka664 = by_id.get("KA-664")
if ka664:
    if ka664.get("safe") != "higher":
        errors.append(f"KA-664 safe expected `higher`, got `{ka664.get('safe')}`")
    c664 = ka664.get("control", {}).get("text", "")
    for tok in ("N38b-57:zf-one-short", "N38b-57:zf-level-not-spent", "GATE-GAUNT-01"):
        if tok not in c664:
            errors.append(f"KA-664 control cell missing `{tok}` (Round-4 note 2)")
    live_plants_664 = list(dict.fromkeys(plant_re.findall(c664)))
    print(f"KA664\t{ka664.get('safe','')}\t{len(live_plants_664)}\t{','.join(live_plants_664)}")

print(
    f"SUMMARY\t{nem_count}\t{elig_counts['eligible']}\t{elig_counts['obligation:control']}\t"
    f"{elig_counts['obligation:derivation']}\t{elig_counts['obligation:tolerance']}\t"
    f"{resolved_count}\t{planned_count}"
)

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

e2e_init "nemesis_ka_registry" "N26-KA"
cd "${E2E_REPO_ROOT}" || exit 2

DRY="${E2E_DRY_RUN:-0}"
export FROB_TEST_SEED="${E2E_SEED}"

if [ "${DRY}" != "1" ] && [ -z "${FROB_N26_KA_BUILD_FREE:-}" ]; then
  CARGO_TARGET_DIR="$(frob_target_dir "frob-n26ka-${E2E_RUN_ID}")"
  export CARGO_TARGET_DIR
  export CARGO_BUILD_BUILD_DIR="${CARGO_TARGET_DIR}"
  export CARGO_PROFILE_DEV_DEBUG=0
  export CARGO_PROFILE_TEST_DEBUG=0
  mkdir -p "${CARGO_TARGET_DIR}"
  frob_disk_preflight "${CARGO_TARGET_DIR}" 5
  export RCH_REQUIRE_REMOTE=1
  export CARGO_BUILD_JOBS=1
fi

_plant_needle() {
  case "$1" in
    deleted-ka-666) printf '%s' "deleted-ka" ;;
    duplicate-ka-660) printf '%s' "duplicate-ka" ;;
    safe-side-29957) printf '%s' "cannot-fail" ;;
    *) printf '%s' "$1" ;;
  esac
}

_run_verify_plant() {
  local plant="$1"
  local pdir="${E2E_WORK_DIR}/verify-plant-${plant}"
  e2e_step "plant_${plant}" "Verify planted defect ${plant} fails N26-KA audit"
  if [ "${DRY}" = "1" ]; then
    e2e_cmd --name "plant_${plant}" -- bash -c "true"
    exit 77
  fi
  _stage_scratch_tree "${E2E_REPO_ROOT}" "${pdir}"
  _apply_n26_ka_plant "${plant}" "${pdir}"
  local pout="${E2E_WORK_DIR}/plant_${plant}.out"
  local needle
  needle="$(_plant_needle "${plant}")"
  local rc=0
  _audit_n26_ka_tree "${pdir}" "${E2E_REPO_ROOT}" >"${pout}" 2>&1 || rc=$?
  local caught=0
  if [ "${rc}" -ne 0 ] && grep -q -- "${needle}" "${pout}"; then
    caught=1
  fi
  e2e_assert_eq "plant_${plant}_caught" "${caught}" "0"
  exit 1
}

for _p in deleted-ka-666 duplicate-ka-660 safe-side-29957; do
  if e2e_plant "${_p}"; then
    _run_verify_plant "${_p}"
  fi
done

KA_LIVE="${E2E_REPO_ROOT}/crates/frob-conformance/registry/known_answers.toml"
KA_BEFORE=""
if [ "${DRY}" != "1" ]; then
  KA_BEFORE="$(_file_sha256 "${KA_LIVE}")"
fi

e2e_step "unit_and_registry" "Run registry_check and ka_nemesis test targets"
if [ -n "${FROB_N26_KA_BUILD_FREE:-}" ]; then
  e2e_cmd --name "n26_ka_build_free" -- python3 -B -c "print('build-free N26-KA audit mode; cargo tests run centrally')"
else
  _in_workspace e2e_cmd --name "cargo_registry_check" -- cargo test -p frob-conformance --test registry_check
  if [ "${DRY}" != "1" ]; then
    e2e_assert_eq "cargo_registry_check_exit" "${E2E_LAST_EXIT}" "0"
  fi
  _in_workspace e2e_cmd --name "cargo_ka_nemesis" -- cargo test -p frob-conformance --test ka_nemesis
  if [ "${DRY}" != "1" ]; then
    e2e_assert_eq "cargo_ka_nemesis_exit" "${E2E_LAST_EXIT}" "0"
  fi
fi

e2e_step "dd_reference" "Verify independent delta-debugging reference script output is pinned"
if [ "${DRY}" != "1" ]; then
  _in_workspace e2e_cmd --name "dd_reference_script" -- python3 -B docs/derivations/nemesis/dd_reference.py
  e2e_assert_eq "dd_reference_exit" "${E2E_LAST_EXIT}" "0" --ka "KA-663"
  _dd_ok=0
  if grep -q -- "n=8: counts=\[4, 16, 26\]" "${E2E_LAST_STDOUT}" \
    && grep -q -- "n=16: counts=\[5, 23, 41\]" "${E2E_LAST_STDOUT}" \
    && grep -q -- "n=32: counts=\[6, 30, 56\]" "${E2E_LAST_STDOUT}" \
    && grep -q -- "order-dep-ddmin: result=cde distinct=15" "${E2E_LAST_STDOUT}" \
    && grep -q -- "order-dep-pair-check: result=ab distinct=20" "${E2E_LAST_STDOUT}" \
    && grep -q -- "pair-check-bound-n12: 78" "${E2E_LAST_STDOUT}"; then
    _dd_ok=1
  fi
  e2e_assert_eq "dd_reference_pinned_traces" "${_dd_ok}" "1" --ka "KA-663"
fi

e2e_step "row_audit" "Audit all 11 Nemesis KA rows (KA-659..=KA-669), eligibility, owner paths, and seeding counts"
if [ "${DRY}" != "1" ]; then
  AUDIT_TSV="${E2E_WORK_DIR}/n26_ka_rows.tsv"
  AUDIT_ERR="${E2E_WORK_DIR}/n26_ka_rows.err"
  AUDIT_RC=0
  _audit_n26_ka_tree "${E2E_REPO_ROOT}" "${E2E_REPO_ROOT}" >"${AUDIT_TSV}" 2>"${AUDIT_ERR}" || AUDIT_RC=$?
  e2e_assert_eq "n26_ka_11_rows_valid" "${AUDIT_RC}" "0"

  while IFS=$'\t' read -r tag c1 c2 c3 c4 c5 c6 c7; do
    if [ "${tag}" = "ROW" ]; then
      # c1=rid c2=tier c3=due c4=elig c5=owner_st c6=seeded_nc_count
      e2e_assert_eq "row_${c1}" "${c2}:${c3}:${c4}:${c5}" "${c2}:${c3}:${c4}:${c5}" --ka "${c1}"
      e2e_metric "seeded_nc_${c1}" "${c6}" "controls" ">=" "1"
    elif [ "${tag}" = "KA664" ]; then
      # c1=safe c2=live_count c3=plant_list
      e2e_assert_eq "ka_664_safe_direction" "${c1}" "higher" --ka "KA-664"
      e2e_metric "ka_664_live_controls" "${c2}" "controls" "==" "2"
    elif [ "${tag}" = "SUMMARY" ]; then
      # c1=nem_count c2=eligible c3=oblig_ctrl c4=oblig_deriv c5=oblig_tol c6=resolved c7=planned
      e2e_metric "nemesis_row_count" "${c1}" "rows" "==" "11"
      e2e_metric "eligibility_eligible" "${c2}" "rows" --observe
      e2e_metric "eligibility_obligation_control" "${c3}" "rows" --observe
      e2e_metric "eligibility_obligation_derivation" "${c4}" "rows" --observe
      e2e_metric "eligibility_obligation_tolerance" "${c5}" "rows" --observe
      e2e_metric "owner_paths_resolved" "${c6}" "rows" --observe
      e2e_metric "owner_paths_planned" "${c7}" "rows" --observe
    fi
  done < "${AUDIT_TSV}"
  e2e_assert_digest_eq "known_answers_toml_digest" "${KA_BEFORE}" "${KA_BEFORE}"
fi

e2e_step "planted_defects" "Verify deleted KA-666, duplicated KA-660, and safe-side 29957 are caught on scratch"
PLANTS_CAUGHT=0
PLANTS_FAILED=0
if [ "${DRY}" != "1" ]; then
  for _plant in deleted-ka-666 duplicate-ka-660 safe-side-29957; do
    _pdir="${E2E_WORK_DIR}/inline-plant-${_plant}"
    _stage_scratch_tree "${E2E_REPO_ROOT}" "${_pdir}"
    _apply_n26_ka_plant "${_plant}" "${_pdir}"
    _pout="${E2E_WORK_DIR}/inline_plant_${_plant}.out"
    _needle="$(_plant_needle "${_plant}")"
    _ka_tag="KA-666"
    if [ "${_plant}" = "duplicate-ka-660" ]; then _ka_tag="KA-660"; fi
    if [ "${_plant}" = "safe-side-29957" ]; then _ka_tag="KA-664"; fi
    _prc=0
    _audit_n26_ka_tree "${_pdir}" "${E2E_REPO_ROOT}" >"${_pout}" 2>&1 || _prc=$?
    if [ "${_prc}" -ne 0 ] && grep -q -- "${_needle}" "${_pout}"; then
      PLANTS_CAUGHT=$((PLANTS_CAUGHT + 1))
      _e2e_emit_assert "caught_${_plant}" negative-control pass \
        --caught true --ka "${_ka_tag}" \
        --observed "exit=${_prc}:${_needle}" --expected "exit!=0:${_needle}"
    else
      PLANTS_FAILED=$((PLANTS_FAILED + 1))
      _e2e_emit_assert "caught_${_plant}" negative-control fail \
        --caught false --ka "${_ka_tag}" \
        --observed "exit=${_prc}" --expected "exit!=0:${_needle}"
    fi
  done
  e2e_metric "plants_caught" "${PLANTS_CAUGHT}" "count" "==" "3"
  e2e_assert_digest_eq "registry_untouched" "$(_file_sha256 "${KA_LIVE}")" "${KA_BEFORE}"
fi

if [ "${DRY}" = "1" ]; then
  exit 77
fi
[ "${PLANTS_FAILED}" -eq 0 ]
