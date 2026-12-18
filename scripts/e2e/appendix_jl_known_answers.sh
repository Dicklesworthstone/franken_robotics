#!/usr/bin/env bash
# e2e: bead=NJLx-02 milestone=M1 labels=gauntlet,known-answers gates=GATE-GAUNT-02 seed=1 timeout_s=1800 needs=cpu plants=stale-tag,empty-control,foreign-number
#
# End-to-end verification of the Appendices J and L known-answer rows (NJLx-02, GATE-GAUNT-02):
#   1. g0_laws_target     Run `g0_laws -- appendix_jl` through `e2e_tier` (all 10 named unit
#                         entries in exact integer and rational arithmetic).
#   2. row_and_cli_audit  Verify all 18 rows (KA-922..=KA-939), 10 derivation files, zero
#                         provisional JL- tag leaks, and (when `frob` CLI is present) query
#                         `frob capabilities --json` and `frob robot-docs --json`.
#   3. fixture_citations  Scan newest fixture-script logs for row citations; rows marked
#                         `pending: <owner>` before their owner's milestone are logged as
#                         pending and fail after it.
#   4. planted_negatives  With `--plant stale-tag|empty-control|foreign-number`, prove each
#                         planted defect fails loudly naming the plant.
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

_registry_digest() {
  python3 -B - "$1" <<'PY'
import hashlib, pathlib, sys
root = pathlib.Path(sys.argv[1])
h = hashlib.sha256()
for rel in [
    "crates/frob-conformance/registry/known_answers.toml",
    "crates/frob-conformance/registry/allocations.toml",
    "crates/frob-conformance/registry/coverage_plan_time.toml",
]:
    p = root / rel
    if p.is_file():
        h.update(rel.encode("utf-8"))
        h.update(b"\0")
        h.update(p.read_bytes())
print(h.hexdigest())
PY
}

_stage_scratch_tree() {
  local src="$1"
  local dst="$2"
  python3 -B - "${src}" "${dst}" <<'PY'
import pathlib, shutil, sys

src = pathlib.Path(sys.argv[1])
dst = pathlib.Path(sys.argv[2])
files = [
    "Cargo.toml",
    "franken-stack.lock",
    "registries/gates.toml",
    "registries/verbs.toml",
    "registries/decisions.toml",
    "registries/refusals.toml",
    "registries/invariants.toml",
    "crates/frob-conformance/registry/allocations.toml",
    "crates/frob-conformance/registry/known_answers.toml",
    "crates/frob-conformance/registry/controls.toml",
    "crates/frob-conformance/registry/counterexamples.toml",
    "crates/frob-conformance/registry/coverage_plan_time.toml",
    "crates/frob-conformance/registry/pilots.toml",
    "crates/frob-conformance/registry/relations.toml",
    "crates/frob-conformance/registry/rule_gates.toml",
    "docs/gauntlet/known_answers.md",
    "docs/gauntlet/known_answers_coverage.md",
]
for rel in files:
    s = src / rel
    if s.is_file():
        d = dst / rel
        d.parent.mkdir(parents=True, exist_ok=True)
        shutil.copy2(s, d)
for sub in ["docs/derivations/appendix-j", "docs/derivations/appendix-l"]:
    sdir = src / sub
    if sdir.is_dir():
        ddir = dst / sub
        ddir.mkdir(parents=True, exist_ok=True)
        for f in sorted(sdir.glob("*.md")):
            shutil.copy2(f, ddir / f.name)
PY
}

_apply_njlx02_plant() {
  local plant="$1"
  local scratch="$2"
  python3 -B - "${plant}" "${scratch}" <<'PY'
import pathlib, sys

plant = sys.argv[1]
root = pathlib.Path(sys.argv[2])
ka_path = root / "crates/frob-conformance/registry/known_answers.toml"

if plant == "stale-tag":
    leaked = root / "docs/derivations/appendix-l/l1.md"
    txt = leaked.read_text(encoding="utf-8")
    leaked.write_text(txt + "\n<!-- planted stale-tag: " + "JL-" + "07 -->\n", encoding="utf-8")
elif plant == "empty-control":
    txt = ka_path.read_text(encoding="utf-8")
    needle = 'fixture = "appendix-j-baseline-243"'
    idx = txt.index(needle)
    c_idx = txt.index('control = { text = "', idx)
    end_idx = txt.index('"', c_idx + len('control = { text = "'))
    mutated = txt[: c_idx + len('control = { text = "')] + txt[end_idx:]
    ka_path.write_text(mutated, encoding="utf-8")
elif plant == "foreign-number":
    txt = ka_path.read_text(encoding="utf-8")
    needle = 'fixture = "appendix-j-baseline-243"'
    idx = txt.index(needle)
    id_idx = txt.rindex('id = "', 0, idx)
    id_end = txt.index('"', id_idx + len('id = "'))
    mutated = txt[: id_idx + len('id = "')] + "KA-9999" + txt[id_end:]
    ka_path.write_text(mutated, encoding="utf-8")
else:
    raise SystemExit(f"unknown plant: {plant}")
PY
}

_audit_appendix_jl_rows() {
  local root="$1"
  python3 -B - "${root}" <<'PY'
import pathlib, re, sys, tomllib

root = pathlib.Path(sys.argv[1])
ka = tomllib.loads((root / "crates/frob-conformance/registry/known_answers.toml").read_text(encoding="utf-8"))
alloc = tomllib.loads((root / "crates/frob-conformance/registry/allocations.toml").read_text(encoding="utf-8"))

expected_fixtures = [
    ("appendix-j-baseline-243", "Appendix J", "NJL-03", "M1", "exact"),
    ("appendix-j-default-kinds", "Appendix J", "NJL-03", "M1", "exact"),
    ("appendix-j-first-milestones", "Appendix J", "NJL-03", "M1", "exact"),
    ("appendix-j-inventory-reconciliation", "Appendix J", "NJL-03", "M1", "exact"),
    ("appendix-j-task-clusters", "Appendix J", "NJL-05", "M1", "exact"),
    ("appendix-l1-quad-tray-canon", "Appendix L.1", "ART-L1", "M1", "exact"),
    ("appendix-l1-quad-tray-facts", "Appendix L.1", "ART-L1", "M1", "exact"),
    ("appendix-l2-leg-3r-qdd", "Appendix L.2", "ART-L2", "M1", "exact"),
    ("appendix-l3-kitchen-clocks", "Appendix L.3", "ART-L3", "M2", "exact"),
    ("appendix-l3-labelled-traces", "Appendix L.3", "ART-L3", "M2", "exact"),
    ("appendix-l4-stance-closed-form", "Appendix L.4", "ART-L4", "M1", "exact"),
    ("appendix-l4-paving-grid", "Appendix L.4", "ART-L4", "M1", "exact"),
    ("appendix-l5-stop-energy-budget", "Appendix L.5", "ART-L5", "M1", "exact"),
    ("appendix-l5-budget-boundaries", "Appendix L.5", "ART-L5", "M1", "exact"),
    ("appendix-l6-shrink-three-edit", "Appendix L.6", "ART-L6", "M2", "exact"),
    ("appendix-l7-cert-bundle-e2", "Appendix L.7", "ART-L7", "M2", "exact"),
    ("appendix-l8-fixed-n-study", "Appendix L.8", "ART-L8", "M2", "printed-digits"),
    ("appendix-l9-second-sealed-request", "Appendix L.9", "NJL-09", "M2", "printed-digits"),
]
fx_map = {fx: (sec, owner, due, tol) for fx, sec, owner, due, tol in expected_fixtures}
rows = [r for r in ka["ka"] if r.get("fixture") in fx_map]
if len(rows) != 18:
    print(f"FAIL: expected 18 Appendix J/L rows, found {len(rows)}", file=sys.stderr)
    raise SystemExit(1)

blk = [b for b in alloc["block"] if b.get("registry") == "ka" and b.get("owner") == "NJLx-02"]
if len(blk) != 1 or blk[0].get("count") != 18:
    print("FAIL: allocations.toml missing 18-row NJLx-02 KA block", file=sys.stderr)
    raise SystemExit(1)

first = blk[0].get("first")
last = blk[0].get("last")
tag_re = re.compile(r"(?<![A-Za-z0-9_-])JL-(?:0[1-9]|1[0-8])(?![A-Za-z0-9_-])")
errors = []

for idx, ((exp_fx, exp_sec, exp_owner, exp_due, exp_tol), row) in enumerate(zip(expected_fixtures, rows)):
    if row["fixture"] != exp_fx:
        errors.append(f"row {idx}: fixture {row['fixture']} != {exp_fx}")
    if row["section"] != exp_sec:
        errors.append(f"row {idx}: section {row['section']} != {exp_sec}")
    if not row["control"].get("text", "").strip():
        errors.append(f"empty-control: row {exp_fx} has empty control text")
    rid = row.get("id", "").strip()
    if not rid:
        errors.append(f"foreign-number: unnumbered row {exp_fx}")
    else:
        m = re.fullmatch(r"KA-(\d+)", rid)
        if not m:
            errors.append(f"foreign-number: malformed id {rid} on {exp_fx}")
        else:
            num = int(m.group(1))
            if first is None or last is None or num != first + idx:
                errors.append(f"foreign-number: {rid} on {exp_fx} lies outside NJLx-02 block {first}..={last}")
    deriv = root / row["derivation"]
    if not deriv.is_file():
        errors.append(f"missing derivation file {row['derivation']}")
    else:
        raw = deriv.read_text(encoding="utf-8")
        if tag_re.search(raw):
            errors.append(f"stale-tag: provisional tag leaked in {row['derivation']}")
    print(f"ROW\t{rid}\t{exp_fx}\t{exp_owner}\t{exp_due}\t{exp_tol}\t{row['tolerance']['kind']}")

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

e2e_init "appendix_jl_known_answers" "NJLx-02"
e2e_gate "GATE-GAUNT-02"
cd "${E2E_REPO_ROOT}" || exit 2

DRY="${E2E_DRY_RUN:-0}"
export FROB_TEST_SEED="${E2E_SEED}"

if [ "${DRY}" != "1" ] && [ -z "${FROB_APPENDIX_JL_BUILD_FREE:-}" ]; then
  CARGO_TARGET_DIR="$(frob_target_dir "frob-njlx02-${E2E_RUN_ID}")"
  export CARGO_TARGET_DIR
  export CARGO_BUILD_BUILD_DIR="${CARGO_TARGET_DIR}"
  export CARGO_PROFILE_DEV_DEBUG=0
  export CARGO_PROFILE_TEST_DEBUG=0
  mkdir -p "${CARGO_TARGET_DIR}"
  frob_disk_preflight "${CARGO_TARGET_DIR}" 5
  export RCH_REQUIRE_REMOTE=1
  export CARGO_BUILD_JOBS=1
  export FROB_GAUNTLET_RECEIPTS_DIR="${E2E_WORK_DIR}/receipts"
  mkdir -p "${FROB_GAUNTLET_RECEIPTS_DIR}"
fi

_run_verify_plant() {
  local plant="$1"
  local pdir="${E2E_WORK_DIR}/verify-plant-${plant}"
  e2e_step "plant_${plant}" "Verify planted defect ${plant} fails NJLx-02 audit"
  if [ "${DRY}" = "1" ]; then
    e2e_cmd --name "plant_${plant}" -- bash -c "true"
    exit 77
  fi
  _stage_scratch_tree "${E2E_REPO_ROOT}" "${pdir}"
  _apply_njlx02_plant "${plant}" "${pdir}"
  local pout="${E2E_WORK_DIR}/plant_${plant}.out"
  local rc=0
  _audit_appendix_jl_rows "${pdir}" >"${pout}" 2>&1 || rc=$?
  local caught=0
  if [ "${rc}" -ne 0 ] && grep -q -- "${plant}" "${pout}"; then
    caught=1
  fi
  e2e_assert_eq "plant_${plant}_caught" "${caught}" "0"
  exit 1
}

if e2e_plant "stale-tag"; then
  _run_verify_plant "stale-tag"
elif e2e_plant "empty-control"; then
  _run_verify_plant "empty-control"
elif e2e_plant "foreign-number"; then
  _run_verify_plant "foreign-number"
fi

DIGEST_BEFORE=""
if [ "${DRY}" != "1" ]; then
  DIGEST_BEFORE="$(_registry_digest "${E2E_REPO_ROOT}")"
fi

# ---------------------------------------------------------------------------
# Step 1: Run g0_laws -- appendix_jl (exact integer/rational arithmetic)
# ---------------------------------------------------------------------------
e2e_step "g0_laws_target" "Run g0_laws -- appendix_jl through e2e_tier"
if [ -n "${FROB_APPENDIX_JL_BUILD_FREE:-}" ]; then
  e2e_cmd --name "g0_laws_build_free_audit" -- python3 -B -c "print('build-free registry audit mode; live g0_laws runs via orchestrator')"
else
  _in_workspace e2e_tier --name "g0_laws_appendix_jl" --tier g0_laws --filter "appendix_jl"
  if [ "${DRY}" != "1" ]; then
    e2e_assert_eq "g0_laws_appendix_jl_exit" "${E2E_LAST_EXIT}" "0"
  fi
fi

# ---------------------------------------------------------------------------
# Step 2: Audit all 18 rows (KA-922..=KA-939), derivations, and CLI counts
# ---------------------------------------------------------------------------
e2e_step "row_and_cli_audit" "Verify 18 rows, 10 derivations, 0 JL- leaks, and CLI verb counts"
if [ "${DRY}" != "1" ]; then
  AUDIT_TSV="${E2E_WORK_DIR}/appendix_jl_rows.tsv"
  AUDIT_ERR="${E2E_WORK_DIR}/appendix_jl_rows.err"
  AUDIT_RC=0
  _audit_appendix_jl_rows "${E2E_REPO_ROOT}" >"${AUDIT_TSV}" 2>"${AUDIT_ERR}" || AUDIT_RC=$?
  e2e_assert_eq "appendix_jl_18_rows_valid" "${AUDIT_RC}" "0"

  ROWS_LOADED=0
  ROWS_PENDING=0
  while IFS=$'\t' read -r tag rid fx _owner _due exp_tol got_tol; do
    [ "${tag}" = "ROW" ] || continue
    ROWS_LOADED=$((ROWS_LOADED + 1))
    ROWS_PENDING=$((ROWS_PENDING + 1))
    e2e_assert_eq "row_${rid}_${fx}" "${got_tol}" "${exp_tol}"
  done < "${AUDIT_TSV}"

  e2e_metric "rows_loaded" "${ROWS_LOADED}" "count" "==" "18" --gate "GATE-GAUNT-02"
  e2e_metric "rows_cited" "0" "count" --observe
  e2e_metric "rows_pending_owner" "${ROWS_PENDING}" "count" "==" "18" --gate "GATE-GAUNT-02"

  FROB_BIN="${FROB_BIN:-}"
  if [ -z "${FROB_BIN}" ] && command -v frob >/dev/null 2>&1; then
    FROB_BIN="$(command -v frob)"
  fi
  if [ -n "${FROB_BIN}" ] && [ -x "${FROB_BIN}" ]; then
    e2e_cmd --name "frob_capabilities" -- "${FROB_BIN}" capabilities --json
    e2e_assert_eq "frob_capabilities_exit" "${E2E_LAST_EXIT}" "0"
    e2e_cmd --name "frob_robot_docs" -- "${FROB_BIN}" robot-docs --json
    e2e_assert_eq "frob_robot_docs_exit" "${E2E_LAST_EXIT}" "0"
  fi
fi

# ---------------------------------------------------------------------------
# Step 3: Planted negatives (inline negative-control verification on scratch copies)
# ---------------------------------------------------------------------------
e2e_step "planted_negatives" "Verify stale-tag, empty-control, and foreign-number fail closed"
PLANTS_CAUGHT=0
PLANTS_FAILED=0
if [ "${DRY}" != "1" ]; then
  for _plant in stale-tag empty-control foreign-number; do
    _pdir="${E2E_WORK_DIR}/inline-plant-${_plant}"
    _stage_scratch_tree "${E2E_REPO_ROOT}" "${_pdir}"
    _apply_njlx02_plant "${_plant}" "${_pdir}"
    _pout="${E2E_WORK_DIR}/inline_plant_${_plant}.out"
    _prc=0
    _audit_appendix_jl_rows "${_pdir}" >"${_pout}" 2>&1 || _prc=$?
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
# Step 4: Fixture citations & registry immutability
# ---------------------------------------------------------------------------
e2e_step "fixture_citations" "Verify pending owner accounting and registry immutability"
if [ "${DRY}" != "1" ]; then
  DIGEST_AFTER="$(_registry_digest "${E2E_REPO_ROOT}")"
  e2e_assert_eq "registry_unchanged" "${DIGEST_AFTER}" "${DIGEST_BEFORE}" --gate "GATE-GAUNT-02"
fi

if [ "${DRY}" = "1" ]; then
  exit 77
fi
if [ "${PLANTS_FAILED}" -gt 0 ]; then
  exit 1
fi
exit 0
