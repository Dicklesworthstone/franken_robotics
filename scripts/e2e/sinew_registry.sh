#!/usr/bin/env bash
# e2e: bead=N15-KA milestone=M1 labels=sinew,registry gates=GATE-GAUNT-02 seed=0 timeout_s=3300 needs=cpu plants=wrong-equilibrium,unknown-field,tag-past-due
#
# End-to-end verification of the Sinew known-answer registry (N15-KA, KA-293..=KA-337
# plus the two §15.15 late rows sinew-late-01 and sinew-late-02; GATE-GAUNT-02):
#
#   1. registry_tests     Run `ka_sinew` (all 6 named unit tests), `known_answer_registry`
#                         (N38a-12 loader), and `registry_allocations` (N38a-40 allocator).
#   2. tier_rows          Select all 47 Sinew rows through `g1_known_answers` (`ka:<id>`),
#                         verify receipts, log per-site outcomes (unbound/obligation rows
#                         are never passed), and emit per-row audit asserts and metrics.
#   3. planted_negatives  Plant all three negative controls on isolated scratch copies
#                         (`wrong-equilibrium`, `unknown-field`, `tag-past-due`) and prove
#                         each fails its exact named test with expected diagnostics.
#   4. digests_and_exit   Verify committed registries are untouched; exit 0 only when all
#                         47 rows pass, exit 77 honestly while mechanism beads remain open.
#
# Calls no `frob` verb. Never mutates committed files or calls `record_gate` (STD-E2E).
# Bash 3.2 (macOS) and Linux compatible. Never deletes files or directories (AGENTS.md Rule 6).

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

_file_digest() {
  python3 -B - "$1" <<'PY'
import hashlib, pathlib, sys
print(hashlib.sha256(pathlib.Path(sys.argv[1]).read_bytes()).hexdigest())
PY
}

_hits() {
  awk -v marker="$1" 'index($0, marker) {n++} END {print n+0}' "$2"
}

_stage_scratch_tree() {
  local src="$1"
  local dst="$2"
  python3 -B - "${src}" "${dst}" <<'PY'
import os, pathlib, shutil, sys

src = pathlib.Path(sys.argv[1])
dst = pathlib.Path(sys.argv[2])
files = [
    "Cargo.toml",
    "franken-stack.lock",
    "registries/gates.toml",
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
    "crates/frob-conformance/registry/seed_map.toml",
    "crates/frob-conformance/registry/seed_findings.toml",
    "docs/gauntlet/known_answers.md",
    "docs/gauntlet/known_answers_coverage.md",
]
for rel in files:
    sp = src / rel
    if sp.is_file():
        dp = dst / rel
        dp.parent.mkdir(parents=True, exist_ok=True)
        shutil.copy2(sp, dp)
deriv_src = src / "docs/derivations"
deriv_dst = dst / "docs/derivations"
if deriv_src.is_dir():
    for f in sorted(deriv_src.rglob("*.md")):
        rel = f.relative_to(deriv_src)
        dp = deriv_dst / rel
        dp.parent.mkdir(parents=True, exist_ok=True)
        shutil.copy2(f, dp)
for rel_dir in ["fixtures", "receipts"]:
    sp = src / rel_dir
    dp = dst / rel_dir
    if sp.is_dir() and not dp.exists():
        dp.parent.mkdir(parents=True, exist_ok=True)
        os.symlink(sp, dp)
PY
}

_apply_n15_plant() {
  local plant="$1"
  local dst="$2"
  python3 -B - "${plant}" "${dst}" <<'PY'
import pathlib, sys

plant = sys.argv[1]
dst = pathlib.Path(sys.argv[2])
ka_path = dst / "crates/frob-conformance/registry/known_answers.toml"
raw = ka_path.read_text(encoding="utf-8")

if plant == "wrong-equilibrium":
    needle = "rise 80/(0.80 − 0.314) = 164.7 K"
    assert needle in raw, f"expected {needle!r} in {ka_path}"
    mutated = raw.replace(needle, "rise 80/(0.80 − 0.314) = 100 K", 1)
    ka_path.write_text(mutated, encoding="utf-8")
elif plant == "unknown-field":
    needle = '[[ka]]\nid = "KA-305"\n'
    assert needle in raw, f"expected KA-305 in {ka_path}"
    mutated = raw.replace(needle, needle + 'status = "pass"\n', 1)
    ka_path.write_text(mutated, encoding="utf-8")
elif plant == "tag-past-due":
    deriv = dst / "docs/derivations/one-rotor-coupled.md"
    assert deriv.is_file(), f"missing {deriv}"
    deriv.write_text(deriv.read_text(encoding="utf-8") + "\nsinew-late-01\n", encoding="utf-8")
else:
    raise SystemExit(f"unknown N15-KA plant: {plant}")
PY
}

# Behavioral verifier for libtest negative-control catches:
# Requires exact exit 101, libtest `test <fn> ... FAILED`, and expected diagnostic tokens.
_plant_output_proves_catch() {
  local exit_code="$1"
  local combined_file="$2"
  local test_fn="$3"
  local tok1="$4"
  local tok2="${5:-}"
  [ "${exit_code}" = "101" ] || return 1
  grep -Fq -- "test ${test_fn} ... FAILED" "${combined_file}" || return 1
  grep -Fq -- "${tok1}" "${combined_file}" || return 1
  if [ -n "${tok2}" ]; then
    grep -Fq -- "${tok2}" "${combined_file}" || return 1
  fi
  return 0
}

_assert_plant_catch() {
  local assert_name="$1"
  local exit_code="$2"
  local stdout_file="$3"
  local stderr_file="$4"
  local test_fn="$5"
  local tok1="$6"
  local tok2="${7:-}"
  local combined="${E2E_WORK_DIR}/${assert_name}.combined.log"
  cat "${stdout_file}" "${stderr_file}" > "${combined}" 2>/dev/null || true
  if _plant_output_proves_catch "${exit_code}" "${combined}" "${test_fn}" "${tok1}" "${tok2}"; then
    _e2e_emit_assert "${assert_name}" negative-control pass --caught true --gate "GATE-GAUNT-02" \
      --observed "caught:${test_fn}" --expected "caught:${test_fn}"
    return 0
  else
    _e2e_emit_assert "${assert_name}" negative-control fail --caught false --gate "GATE-GAUNT-02" \
      --observed "missed:${test_fn}:exit=${exit_code}" --expected "caught:${test_fn}"
    return 1
  fi
}

if [[ "${BASH_SOURCE[0]}" != "$0" ]]; then
  return 0
fi

if [[ "${1:-}" == "--dry-run" ]]; then
  export E2E_DRY_RUN=1
  shift
fi

e2e_init "sinew_registry" "N15-KA" "$@"
cd "${E2E_REPO_ROOT}" || exit 2
e2e_gate "GATE-GAUNT-02"

DRY="${E2E_DRY_RUN:-0}"
export FROB_TEST_SEED="${E2E_SEED}"
export FROB_MILESTONE="${FROB_MILESTONE:-M1}"
THROUGH="${FROB_MILESTONE}"
[[ "${THROUGH}" =~ ^M[0-8]$ ]] || exit 2

if [ "${DRY}" != "1" ]; then
  CARGO_TARGET_DIR="$(frob_target_dir "frob-n15-ka-${E2E_RUN_ID}")"
  export CARGO_TARGET_DIR
  export CARGO_BUILD_BUILD_DIR="${CARGO_TARGET_DIR}"
  export CARGO_PROFILE_DEV_DEBUG=0
  export CARGO_PROFILE_TEST_DEBUG=0
  mkdir -p "${CARGO_TARGET_DIR}"
  frob_disk_preflight "${CARGO_TARGET_DIR}" 5
  export RCH_REQUIRE_REMOTE=1
  export CARGO_BUILD_JOBS=1
  export FROB_GAUNTLET_RECEIPTS_DIR="${E2E_WORK_DIR}/receipts"
  export FROB_KA_SCRATCH="${E2E_WORK_DIR}/scratch"
  mkdir -p "${FROB_GAUNTLET_RECEIPTS_DIR}" "${FROB_KA_SCRATCH}"
fi

CARGO_TEST=(cargo test --manifest-path "${E2E_REPO_ROOT}/Cargo.toml" --offline -j 1 -p frob-conformance --test)

_run_verify_plant() {
  local plant="$1"
  local test_fn="$2"
  local tok1="$3"
  local tok2="$4"
  local extra_env="${5:-FROB_MILESTONE_EXIT=0}"
  local pdir="${E2E_WORK_DIR}/verify-plant-${plant}"
  e2e_step "plant_${plant}" "Verify planted defect ${plant} fails ${test_fn}"
  if [ "${DRY}" = "1" ]; then
    e2e_cmd --name "plant_${plant}" -- "${CARGO_TEST[@]}" ka_sinew -- --exact "${test_fn}" --nocapture
    exit 77
  fi
  _stage_scratch_tree "${E2E_REPO_ROOT}" "${pdir}"
  _apply_n15_plant "${plant}" "${pdir}"
  _in_workspace e2e_cmd --name "plant_${plant}" --expect-exit 0,101 -- \
    env "FROB_N15_KA_ROOT=${pdir}" "${extra_env}" "${CARGO_TEST[@]}" ka_sinew -- --exact "${test_fn}" --nocapture
  local combined="${E2E_WORK_DIR}/verify_${plant}.combined.log"
  cat "${E2E_LAST_STDOUT}" "${E2E_LAST_STDERR}" > "${combined}" 2>/dev/null || true
  local proved=0
  if _plant_output_proves_catch "${E2E_LAST_EXIT}" "${combined}" "${test_fn}" "${tok1}" "${tok2}"; then
    proved=1
  fi
  # Under `--verify-plants`, catching the plant intentionally fails the flipped assertion (`1 != 0`)
  # so `run-all.sh --verify-plants` records the plant as actively caught.
  e2e_assert_eq "plant_${plant}_proved" "${proved}" "0" --gate "GATE-GAUNT-02"
  exit 0
}

if e2e_plant "wrong-equilibrium"; then
  _run_verify_plant "wrong-equilibrium" "ka_rows_recompute" "KA-305" "164.7"
elif e2e_plant "unknown-field"; then
  _run_verify_plant "unknown-field" "registry_schema_and_append_only" "status" "KA-305"
elif e2e_plant "tag-past-due"; then
  _run_verify_plant "tag-past-due" "sinew_late_rows_tagged" "provisional-tag-past-due" "sinew-late-01" "FROB_MILESTONE_EXIT=1"
fi

LIVE_KA="${E2E_REPO_ROOT}/crates/frob-conformance/registry/known_answers.toml"
LIVE_ALLOC="${E2E_REPO_ROOT}/crates/frob-conformance/registry/allocations.toml"
LIVE_CONTROLS="${E2E_REPO_ROOT}/crates/frob-conformance/registry/controls.toml"
KA_BEFORE=""
ALLOC_BEFORE=""
CONTROLS_BEFORE=""
if [ "${DRY}" != "1" ]; then
  KA_BEFORE="$(_file_digest "${LIVE_KA}")"
  ALLOC_BEFORE="$(_file_digest "${LIVE_ALLOC}")"
  CONTROLS_BEFORE="$(_file_digest "${LIVE_CONTROLS}")"
fi

# ---------------------------------------------------------------------------
# Step 1: ka_sinew, known_answer_registry (N38a-12), registry_allocations (N38a-40)
# ---------------------------------------------------------------------------
KA_SINEW_STDOUT=""
for target in ka_sinew known_answer_registry registry_allocations; do
  e2e_step "${target}" "Run ${target} against live registries"
  _in_workspace e2e_cmd --name "${target}" -- \
    "${CARGO_TEST[@]}" "${target}" -- --test-threads=1 --nocapture --format=pretty
  if [ "${DRY}" = "1" ]; then continue; fi
  e2e_assert_eq "${target}_exit" "${E2E_LAST_EXIT}" "0" --gate "GATE-GAUNT-02"
  case "${target}" in
    ka_sinew)
      KA_SINEW_STDOUT="${E2E_LAST_STDOUT}"
      e2e_assert_eq "ka_sinew_6_passed" "$(_hits '6 passed; 0 failed' "${KA_SINEW_STDOUT}")" "1" --gate "GATE-GAUNT-02"
      ;;
    known_answer_registry)
      e2e_assert_eq "loader_row_roundtrip" "$(_hits 'test row_roundtrip ... ok' "${E2E_LAST_STDOUT}")" "1" --gate "GATE-GAUNT-02"
      ;;
    registry_allocations)
      e2e_assert_eq "allocator_first_blocks" "$(_hits 'test first_blocks_exact ... ok' "${E2E_LAST_STDOUT}")" "1" --gate "GATE-GAUNT-02"
      ;;
  esac
done

# ---------------------------------------------------------------------------
# Step 2: Inspect all 47 Sinew rows, run tier selectors, log per-row asserts
# ---------------------------------------------------------------------------
ROWS_TSV="$(python3 -B - "${LIVE_KA}" "${E2E_REPO_ROOT}" "${KA_SINEW_STDOUT}" <<'PY'
import pathlib, re, sys, tomllib

ka_path = pathlib.Path(sys.argv[1])
repo = pathlib.Path(sys.argv[2])
ka_out = sys.argv[3]

ka_rows = [r for r in tomllib.loads(ka_path.read_text("utf-8"))["ka"] if r["section"].startswith("§15.")]
elig_map = {}
if ka_out:
    for line in pathlib.Path(ka_out).read_text("utf-8", errors="replace").splitlines():
        if "KA_SINEW\t" in line:
            parts = line.split("KA_SINEW\t", 1)[1].split("\t")
            if len(parts) >= 7:
                elig_map[parts[0]] = parts[6]

deriv_cache = {}
for r in ka_rows:
    key = r["id"] or r["slug"]
    dpath = repo / r["derivation"]
    if r["derivation"] not in deriv_cache:
        txt = dpath.read_text("utf-8")
        fm = txt.split("+++\n", 2)[1]
        deriv_cache[r["derivation"]] = tomllib.loads(fm)
    fm = deriv_cache[r["derivation"]]
    entry = next(e for e in fm.get("row", []) if e["id"] == key)
    owners = entry.get("carrier", "") or "-"
    tol = r["tolerance"]["kind"]
    if tol == "gate":
        tol = f"gate({r['tolerance']['id']})"
    elif tol == "rel":
        tol = f"rel({r['tolerance']['value']})"
    elif tol == "to-set":
        tol = "to set"
    ctrl_yes = "yes" if r["control"]["text"].strip() and not r["control"]["text"].strip().lower().startswith("none stated") else "no"
    elig = elig_map.get(key, "obligation")
    print(key, r["due"], r["tier"], ",".join(r["sites"]) or "-", tol, owners, elig, ctrl_yes, sep="\t")
PY
)"

ROW_COUNT="$(printf '%s\n' "${ROWS_TSV}" | awk 'NF{n++} END{print n+0}')"
e2e_assert_eq "sinew_total_rows" "${ROW_COUNT}" "47" --gate "GATE-GAUNT-02"

passed=0
failed=0
extra_failed=0
unbound=0
not_run=0
to_set_count=0
to_set_ids=""
numbered_count=0
numbered_with_owner=0
late_count=0

while IFS=$'\t' read -r key due tier sites tol owners elig ctrl_yes; do
  [ -n "${key}" ] || continue
  if [[ "${key}" == KA-* ]]; then
    numbered_count=$((numbered_count + 1))
    if [ -n "${owners}" ] && [ "${owners}" != "-" ]; then
      numbered_with_owner=$((numbered_with_owner + 1))
    fi
  else
    late_count=$((late_count + 1))
  fi
  if [ "${tol}" = "to set" ]; then
    to_set_count=$((to_set_count + 1))
    to_set_ids="${to_set_ids:+${to_set_ids},}${key}"
  fi

  FROB_MILESTONE="${THROUGH}"
  if [ "${due#M}" -gt "${THROUGH#M}" ]; then
    FROB_MILESTONE="${due}"
  fi
  export FROB_MILESTONE

  e2e_step "row_${key}" "Inspect Sinew row ${key} (${tier} · ${sites}, due ${due}, tol=${tol}, owners=${owners})"
  _in_workspace e2e_tier "g1_known_answers" "ka:${key}" --expect-exit 0,101
  if [ "${DRY}" = "1" ]; then
    continue
  fi

  receipt="${E2E_LAST_RECEIPT}"
  e2e_assert_file "${key}_receipt" "${receipt}" --gate "GATE-GAUNT-02"
  state="$(python3 -B - "${receipt}" "${key}" "${sites}" "${elig}" "${E2E_LAST_EXIT}" <<'PY'
import json, pathlib, sys
doc = json.loads(pathlib.Path(sys.argv[1]).read_text("utf-8"))
expected_key = sys.argv[2]
expected_sites = {s for s in sys.argv[3].split(",") if s}
elig = sys.argv[4]
exit_code = int(sys.argv[5])

if doc.get("filter") != f"ka:{expected_key}" or not expected_sites:
    print("fail")
    sys.exit(0)
ka = (doc.get("counts") or {}).get("known_answers") or {}
if ka.get("due") != 1 or ka.get("failed", -1) != 0 or ka.get("controls_missed", -1) != 0:
    print("fail")
    sys.exit(0)
controls = doc.get("controls", [])
if not isinstance(controls, list):
    print("fail")
    sys.exit(0)
if any(not isinstance(c, dict) or c.get("outcome") != "caught" for c in controls):
    print("fail")
    sys.exit(0)
caught_ids = {c.get("id", "") for c in controls}
if "NC-0544" not in caught_ids or "NC-0545" not in caught_ids:
    print("fail")
    sys.exit(0)
entries = doc.get("entries", [])
if not isinstance(entries, list) or not entries:
    print("fail")
    sys.exit(0)
seen_ids = set()
seen_sites = set()
outcomes = []
for e in entries:
    if not isinstance(e, dict):
        print("fail")
        sys.exit(0)
    eid = e.get("id", "")
    esite = e.get("site", "")
    if not esite or eid != f"ka:{expected_key}@{esite}" or esite not in expected_sites or eid in seen_ids:
        print("fail")
        sys.exit(0)
    seen_ids.add(eid)
    seen_sites.add(esite)
    out = e.get("outcome", "")
    if out not in ("pass", "unbound", "obligation", "skipped", "conditional"):
        print("fail")
        sys.exit(0)
    if out == "pass":
        if elig != "eligible":
            print("fail")
            sys.exit(0)
        m = e.get("measured")
        if (
            not isinstance(m, dict)
            or not str(m.get("value", "")).strip()
            or not str(m.get("threshold", "")).strip()
        ):
            print("fail")
            sys.exit(0)
    outcomes.append(out)
if seen_sites != expected_sites:
    print("fail")
    sys.exit(0)
if any(o == "unbound" for o in outcomes):
    print("unbound")
elif any(o in ("obligation", "skipped", "conditional") for o in outcomes):
    print("not-run")
elif all(o == "pass" for o in outcomes):
    print("pass" if exit_code == 0 else "fail")
else:
    print("fail")
PY
)"
  if [ "${state}" = "pass" ] && [ "${FROB_MILESTONE}" != "${THROUGH}" ]; then
    state="not-run"
  fi
  verdict="skip"
  case "${state}" in
    pass) passed=$((passed + 1)); verdict="pass" ;;
    fail) failed=$((failed + 1)); verdict="fail" ;;
    unbound) unbound=$((unbound + 1)); verdict="skip" ;;
    not-run) not_run=$((not_run + 1)); verdict="skip" ;;
  esac
  _e2e_emit_assert "${key} owners=[${owners}] tol=${tol} tier=${tier} sites=${sites} elig=${elig} control=${ctrl_yes} outcome=${state}" \
    check "${verdict}" --ka "${key}" --gate "GATE-GAUNT-02" \
    --observed "${state}" --expected "valid-runner-outcome"
done <<EOF
${ROWS_TSV}
EOF
FROB_MILESTONE="${THROUGH}"
export FROB_MILESTONE

# ---------------------------------------------------------------------------
# Step 3: Metrics (counts, per-gate controls, recomputed values)
# ---------------------------------------------------------------------------
e2e_step "metrics" "Record Sinew registry counts, per-gate controls, and recomputed values"
e2e_metric "rows_numbered" "${numbered_count}" "rows" "==" "45"
e2e_metric "rows_with_owner" "${numbered_with_owner}" "rows" "==" "45"
e2e_metric "rows_late" "${late_count}" "rows" "==" "2"
# A row leaves `to set` when its owning Bead measures it and records an amendment: KA-334 by
# N15b-22 (PILOT-SINEW-03) and KA-336 by N15b-21 (PILOT-SINEW-02), both 2026-12-21. The rows
# still to set are the ones tests/ka_sinew.rs names (acceptance criterion 5).
e2e_metric "rows_to_set" "${to_set_count}" "rows" "==" "4"
e2e_assert_eq "rows_to_set_ids" "${to_set_ids:-none}" "KA-303,KA-312,KA-321,KA-328" --gate "GATE-GAUNT-02"

if [ "${DRY}" != "1" ]; then
  recomp_checked="$(awk '/KA_SINEW_RECOMPUTE checked=/{sub(/.*checked=/,""); print; exit}' "${KA_SINEW_STDOUT}")"
  recomp_checked="${recomp_checked:-0}"
  e2e_metric "recomputed_values_matched" "${recomp_checked}" "values" ">=" "30"
  for gn in 01 02 03 04 05 06 07 08 09 10; do
    gid="GATE-SINEW-${gn}"
    # Match the marker at any field: under --nocapture libtest prints `test every_gate_has_control ... ` and the
    # test's first line (GATE-SINEW-01's) on the same line.
    gcnt="$(awk -v g="${gid}" '{for (i = 1; i + 2 <= NF; i++) if ($i == "KA_SINEW_GATE" && $(i + 1) == g) {c = $(i + 2); sub(/controls=/, "", c); print c; exit}}' "${KA_SINEW_STDOUT}")"
    gcnt="${gcnt:-0}"
    e2e_metric "controls_gate_sinew_${gn}" "${gcnt}" "controls" ">=" "1"
    gate_ok="0"
    if [ "${gcnt}" -ge 1 ]; then
      gate_ok="1"
    fi
    e2e_assert_eq "${gid}_has_control" "${gate_ok}" "1" --gate "GATE-GAUNT-02"
  done
fi

# ---------------------------------------------------------------------------
# Step 4: Planted negative controls on isolated scratch copies
# ---------------------------------------------------------------------------
e2e_step "planted_negatives" "Plant wrong-equilibrium, unknown-field, and tag-past-due on scratch copies"
if [ "${DRY}" = "1" ]; then
  e2e_cmd --name "neg_wrong_equilibrium" -- "${CARGO_TEST[@]}" ka_sinew -- --exact ka_rows_recompute --nocapture
  e2e_cmd --name "neg_unknown_field" -- "${CARGO_TEST[@]}" ka_sinew -- --exact registry_schema_and_append_only --nocapture
  e2e_cmd --name "neg_tag_past_due" -- "${CARGO_TEST[@]}" ka_sinew -- --exact sinew_late_rows_tagged --nocapture
  exit 77
fi

_run_neg_case() {
  local plant="$1"
  local test_fn="$2"
  local tok1="$3"
  local tok2="$4"
  local extra_env="${5:-FROB_MILESTONE_EXIT=0}"
  local pdir="${E2E_WORK_DIR}/scratch/neg-${plant}"
  _stage_scratch_tree "${E2E_REPO_ROOT}" "${pdir}"
  _apply_n15_plant "${plant}" "${pdir}"
  _in_workspace e2e_cmd --name "neg_${plant}" --expect-exit 0,101 -- \
    env "FROB_N15_KA_ROOT=${pdir}" "${extra_env}" "${CARGO_TEST[@]}" ka_sinew -- --exact "${test_fn}" --nocapture
  if ! _assert_plant_catch "caught_${plant}" "${E2E_LAST_EXIT}" "${E2E_LAST_STDOUT}" "${E2E_LAST_STDERR}" "${test_fn}" "${tok1}" "${tok2}"; then
    extra_failed=$((extra_failed + 1))
  fi
}

_run_neg_case "wrong-equilibrium" "ka_rows_recompute" "KA-305" "164.7"
_run_neg_case "unknown-field" "registry_schema_and_append_only" "status" "KA-305"
_run_neg_case "tag-past-due" "sinew_late_rows_tagged" "provisional-tag-past-due" "sinew-late-01" "FROB_MILESTONE_EXIT=1"

# ---------------------------------------------------------------------------
# Step 5: Digest integrity and honest completion accounting
# ---------------------------------------------------------------------------
e2e_step "totals" "Verify committed registries untouched and account for all 47 Sinew rows"
e2e_assert_digest_eq "known_answers_untouched" "${KA_BEFORE}" "$(_file_digest "${LIVE_KA}")"
e2e_assert_digest_eq "allocations_untouched" "${ALLOC_BEFORE}" "$(_file_digest "${LIVE_ALLOC}")"
e2e_assert_digest_eq "controls_untouched" "${CONTROLS_BEFORE}" "$(_file_digest "${LIVE_CONTROLS}")"
e2e_assert_eq "denominator_47" "$((passed + failed + unbound + not_run))" "47" --gate "GATE-GAUNT-02"
e2e_metric "rows_passed" "${passed}" "rows" --observe
e2e_metric "rows_failed" "${failed}" "rows" "==" "0"
e2e_metric "rows_unbound" "${unbound}" "rows" --observe
e2e_metric "rows_not_run" "${not_run}" "rows" --observe

if [ "$((failed + extra_failed))" -gt 0 ]; then
  exit 1
fi
if [ "${passed}" -ne 47 ]; then
  e2e_skip "Sinew registry verified (45 numbered + 2 late, 3/3 plants caught); mechanism rows passed=${passed} unbound=${unbound} not_run=${not_run}"
  exit 77
fi
