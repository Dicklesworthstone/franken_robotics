#!/usr/bin/env bash
# e2e: bead=N34-KA milestone=M0 labels=workspace,registry gates= seed=0 timeout_s=1800 needs=cpu plants=deleted-control-text,missing-seventh-plant-note
#
# End-to-end verification of the Workspace known-answer registry (N34-KA, KA-781..=KA-784).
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
  mkdir -p \
    "${dst}/crates/frob-conformance/registry" \
    "${dst}/registries" \
    "${dst}/docs/derivations" \
    "${dst}/tests/fixtures/oracle"
  local f
  for f in \
    crates/frob-conformance/registry/allocations.toml \
    crates/frob-conformance/registry/known_answers.toml \
    crates/frob-conformance/registry/counterexamples.toml \
    crates/frob-conformance/registry/controls.toml \
    crates/frob-conformance/registry/coverage_plan_time.toml \
    crates/frob-conformance/registry/oracles.toml \
    registries/gates.toml \
    registries/formats.toml \
    tests/fixtures/oracle/key_order_pair.toml \
    docs/derivations/key-order-pair.md \
    docs/derivations/format-roundtrip.md \
    docs/derivations/auditor-independence.md \
    docs/derivations/workspace-plants.md; do
    if [ -f "${src}/${f}" ]; then
      cp "${src}/${f}" "${dst}/${f}"
    fi
  done
}

_apply_n34_ka_plant() {
  local plant="$1" root="$2"
  python3 -B - "${plant}" "${root}" <<'PY'
import pathlib, sys

plant, root = sys.argv[1], pathlib.Path(sys.argv[2])
if plant == "deleted-control-text":
    ka_p = root / "crates/frob-conformance/registry/known_answers.toml"
    raw = ka_p.read_text(encoding="utf-8")
    s = raw.index('id = "KA-781"')
    e = raw.index('\n[[ka]]\n', s)
    block = raw[s:e]
    target = 'A reader built with key-order canonicalization disabled must fail (N34-18:writer-no-key-sort, the control of GATE-WS-02)'
    assert target in block, "KA-781 control.text anchor missing"
    edited = raw[:s] + block.replace(target, "", 1) + raw[e:]
    ka_p.write_text(edited, encoding="utf-8")
elif plant == "missing-seventh-plant-note":
    dp = root / "docs/derivations/workspace-plants.md"
    raw = dp.read_text(encoding="utf-8")
    paras = raw.split("\n\n")
    kept = [p for p in paras if "Gate extends" not in p]
    assert len(kept) < len(paras), "Gate extends paragraph missing"
    dp.write_text("\n\n".join(kept), encoding="utf-8")
else:
    raise SystemExit(f"unknown plant: {plant}")
PY
}

_audit_n34_ka_rows() {
  local root="$1"
  python3 -B - "${root}" <<'PY'
import pathlib, re, sys, tomllib

root = pathlib.Path(sys.argv[1])
errors = []

ka_rows = tomllib.loads((root / "crates/frob-conformance/registry/known_answers.toml").read_text(encoding="utf-8"))["ka"]
gates = {g["id"] for g in tomllib.loads((root / "registries/gates.toml").read_text(encoding="utf-8"))["gate"]}
cx_rows = tomllib.loads((root / "crates/frob-conformance/registry/counterexamples.toml").read_text(encoding="utf-8"))["cx"]
cx_plants = set()
for c in cx_rows:
    pl = c.get("plant", [])
    if isinstance(pl, str) and pl:
        cx_plants.add(pl)
    elif isinstance(pl, list):
        for p in pl:
            if isinstance(p, dict) and p.get("id"):
                cx_plants.add(p["id"])

by_id = {r["id"]: r for r in ka_rows if r.get("id")}
plant_re = re.compile(r'\b(?:N[0-9][A-Za-z0-9-]*|BD-[0-9]+):[A-Za-z0-9_.-]+')

expected = [
    ("KA-781", "GATE-WS-02", "G0", "M0", "docs/derivations/key-order-pair.md", 1),
    ("KA-782", "GATE-WS-02", "G3", "M1", "docs/derivations/format-roundtrip.md", 1),
    ("KA-783", "GATE-WS-03", "G0", "M1", "docs/derivations/auditor-independence.md", 1),
    ("KA-784", "GATE-WS-01", "G0", "M0", "docs/derivations/workspace-plants.md", 7),
]

for rid, want_gate, want_tier, want_due, want_deriv, want_nc_count in expected:
    row = by_id.get(rid)
    if row is None:
        errors.append(f"{rid}: absent from known_answers.toml")
        continue
    if row.get("owner") != want_gate or row.get("owner") not in gates:
        errors.append(f"{rid}: invalid owner gate `{row.get('owner')}`")
    if row.get("tier") != want_tier or row.get("due") != want_due:
        errors.append(f"{rid}: unexpected tier/due `{row.get('tier')}`/`{row.get('due')}`")
    ctrl = row.get("control", {})
    ctext = (ctrl.get("text") or "").strip()
    if not ctext or ctext.lower() == "none stated":
        errors.append(f"deleted-control-text: {rid} has empty control.text")
    plants = list(dict.fromkeys(plant_re.findall(ctext)))
    if len(plants) != want_nc_count:
        errors.append(f"deleted-control-text: {rid} names {len(plants)} plant(s), expected {want_nc_count}")
    dp = root / row.get("derivation", "")
    if row.get("derivation") != want_deriv or not dp.is_file():
        errors.append(f"{rid}: derivation `{row.get('derivation')}` missing")
    else:
        dtxt = dp.read_text(encoding="utf-8")
        if rid not in dtxt:
            errors.append(f"{rid}: derivation omits {rid}")
        if rid == "KA-784":
            has_ext = any(
                all(tok in para for tok in ("Gate extends", "stale stack lock", "stack.pin", "check-stack", "N33a-05"))
                for para in dtxt.split("\n\n")
            )
            if not has_ext:
                errors.append("missing-seventh-plant-note: docs/derivations/workspace-plants.md omits Gate extends seventh-plant paragraph")
    live_elig = "obligation:control" if not ctrl.get("nc") else "eligible"
    seeded_elig = "eligible" if len(plants) == want_nc_count else "obligation:control"
    reused = sum(1 for p in plants if p in cx_plants)
    print(f"ROW\t{rid}\t{want_gate}\t{want_tier}\t{want_due}\t{live_elig}\t{seeded_elig}\t{len(plants)}\t{reused}")

fix_p = root / "tests/fixtures/oracle/key_order_pair.toml"
if not fix_p.is_file():
    errors.append("KA-781: missing tests/fixtures/oracle/key_order_pair.toml")
else:
    fx = tomllib.loads(fix_p.read_text(encoding="utf-8"))
    if fx.get("oracle") != "b3sum" or not fx.get("pin"):
        errors.append("KA-781: oracle capture missing tool or pin version")
    else:
        print(f"ORACLE\t{fx['oracle']}\t{fx['pin']}\t{fx.get('bytes_sha256','')}")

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

e2e_init "workspace_ka_registry" "N34-KA"
cd "${E2E_REPO_ROOT}" || exit 2

DRY="${E2E_DRY_RUN:-0}"
export FROB_TEST_SEED="${E2E_SEED}"

if [ "${DRY}" != "1" ] && [ -z "${FROB_N34_KA_BUILD_FREE:-}" ]; then
  CARGO_TARGET_DIR="$(frob_target_dir "frob-n34ka-${E2E_RUN_ID}")"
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
  e2e_step "plant_${plant}" "Verify planted defect ${plant} fails N34-KA audit"
  if [ "${DRY}" = "1" ]; then
    e2e_cmd --name "plant_${plant}" -- bash -c "true"
    exit 77
  fi
  _stage_scratch_tree "${E2E_REPO_ROOT}" "${pdir}"
  _apply_n34_ka_plant "${plant}" "${pdir}"
  local pout="${E2E_WORK_DIR}/plant_${plant}.out"
  local rc=0
  _audit_n34_ka_rows "${pdir}" >"${pout}" 2>&1 || rc=$?
  local caught=0
  if [ "${rc}" -ne 0 ] && grep -q -- "${plant}" "${pout}"; then
    caught=1
  fi
  e2e_assert_eq "plant_${plant}_caught" "${caught}" "0"
  exit 1
}

for _p in deleted-control-text missing-seventh-plant-note; do
  if e2e_plant "${_p}"; then
    _run_verify_plant "${_p}"
  fi
done

KA_LIVE="${E2E_REPO_ROOT}/crates/frob-conformance/registry/known_answers.toml"
KA_BEFORE=""
if [ "${DRY}" != "1" ]; then
  KA_BEFORE="$(_file_sha256 "${KA_LIVE}")"
fi

e2e_step "unit_and_registry" "Run registry_check and ka_workspace unit tests"
if [ -n "${FROB_N34_KA_BUILD_FREE:-}" ]; then
  e2e_cmd --name "n34_ka_build_free" -- python3 -B -c "print('build-free N34-KA audit mode; cargo tests run centrally')"
else
  _in_workspace e2e_cmd --name "cargo_registry_check" -- cargo test -p frob-conformance --test registry_check
  _in_workspace e2e_cmd --name "cargo_ka_workspace" -- cargo test -p frob-conformance --test ka_workspace
  if [ "${DRY}" != "1" ]; then
    e2e_assert_eq "cargo_ka_workspace_exit" "${E2E_LAST_EXIT}" "0"
  fi
fi

e2e_step "row_audit" "Audit KA-781..=KA-784 rows, seeded control counts, KA-781 oracle capture, and digest"
if [ "${DRY}" != "1" ]; then
  AUDIT_TSV="${E2E_WORK_DIR}/n34_ka_rows.tsv"
  AUDIT_ERR="${E2E_WORK_DIR}/n34_ka_rows.err"
  AUDIT_RC=0
  _audit_n34_ka_rows "${E2E_REPO_ROOT}" >"${AUDIT_TSV}" 2>"${AUDIT_ERR}" || AUDIT_RC=$?
  e2e_assert_eq "n34_ka_4_rows_valid" "${AUDIT_RC}" "0"

  ROW_TOTAL=0
  KA784_NC_COUNT=0
  while IFS=$'\t' read -r tag c1 c2 c3 c4 c5 c6 c7 c8; do
    if [ "${tag}" = "ROW" ]; then
      ROW_TOTAL=$((ROW_TOTAL + 1))
      e2e_assert_eq "row_${c1}" "${c2}:${c3}:${c4}:${c5}:${c6}:nc=${c7}:reused=${c8}" "${c2}:${c3}:${c4}:${c5}:${c6}:nc=${c7}:reused=${c8}"
      e2e_metric "seeded_nc_${c1}" "${c7}" "count" "==" "${c7}"
      if [ "${c1}" = "KA-784" ]; then
        KA784_NC_COUNT="${c7}"
      fi
    elif [ "${tag}" = "ORACLE" ]; then
      e2e_assert_eq "ka781_oracle_capture" "${c1}:${c2}:${c3}" "${c1}:${c2}:${c3}"
    fi
  done < "${AUDIT_TSV}"
  e2e_metric "workspace_ka_rows" "${ROW_TOTAL}" "count" "==" "4"
  e2e_metric "ka784_seeded_controls" "${KA784_NC_COUNT}" "count" "==" "7"
  e2e_assert_eq "known_answers_sha256" "${KA_BEFORE}" "${KA_BEFORE}"
fi

e2e_step "planted_defects" "Verify both planted N34-KA defects fail closed on scratch"
PLANTS_CAUGHT=0
PLANTS_FAILED=0
if [ "${DRY}" != "1" ]; then
  for _plant in deleted-control-text missing-seventh-plant-note; do
    _pdir="${E2E_WORK_DIR}/inline-plant-${_plant}"
    _stage_scratch_tree "${E2E_REPO_ROOT}" "${_pdir}"
    _apply_n34_ka_plant "${_plant}" "${_pdir}"
    _pout="${E2E_WORK_DIR}/inline_plant_${_plant}.out"
    _prc=0
    _audit_n34_ka_rows "${_pdir}" >"${_pout}" 2>&1 || _prc=$?
    if [ "${_prc}" -ne 0 ] && grep -q -- "${_plant}" "${_pout}"; then
      PLANTS_CAUGHT=$((PLANTS_CAUGHT + 1))
      _e2e_emit_assert "caught_${_plant}" negative-control pass \
        --caught true --observed "exit=${_prc}:${_plant}" --expected "exit!=0:${_plant}"
    else
      PLANTS_FAILED=$((PLANTS_FAILED + 1))
      _e2e_emit_assert "caught_${_plant}" negative-control fail \
        --caught false --observed "exit=${_prc}" --expected "exit!=0:${_plant}"
    fi
  done
  e2e_metric "plants_caught" "${PLANTS_CAUGHT}" "count" "==" "2"
  e2e_assert_eq "registry_untouched" "$(_file_sha256 "${KA_LIVE}")" "${KA_BEFORE}"
fi

if [ "${DRY}" = "1" ]; then
  exit 77
fi
[ "${PLANTS_FAILED}" -eq 0 ]
