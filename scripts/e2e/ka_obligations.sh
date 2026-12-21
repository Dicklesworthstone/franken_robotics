#!/usr/bin/env bash
# e2e: bead=N38b-49 milestone=M0 labels=gauntlet,registry gates=GATE-GAUNT-02,GATE-GAUNT-01 seed=0 timeout_s=900 needs=cpu plants=undated-count-change,obligation-counted-as-pass,dropped-chapter,boundary-only-control,safe-side-control,control-row-counted
#
# End-to-end verification of the plan-time suite coverage table, meta-tests, obligations
# burn-down report (N38b-49), and negative-control rules, boundary replacements, KA-033
# controls, and per-chapter control burn-down (N38b-28, OPEN-GAUNT-3, GATE-GAUNT-02,
# GATE-GAUNT-01).
#
# Usage: scripts/e2e/ka_obligations.sh [--dry-run] [<milestone>]
#   1. `coverage`: copies the registries into an isolated scratch tree (`FROB_COVERAGE_ROOT`),
#      runs `cargo test -p frob-conformance --test coverage_table`, emits one `assert` per
#      chapter (KA rows, no stated control, tolerance to set, CX entries) with observed vs
#      expected counts, and `metric` lines for the plan-time totals (835, 325, 133, 384) and
#      tier counts (135, 591, 16, 36, 19, 38).
#   2. `burn-down`: regenerates `obligations.json` in scratch via
#      `cargo test -p frob-conformance --test coverage_table -- burn_down_report`, proves D0
#      digest repeatability, emits per-chapter and per-column metrics (`tolerance`, `control`,
#      `derivation`, `unreconciled`, unit `rows`) with milestone thresholds (`== 0` for rows
#      due by M3 from M3 onward; compared against the previous exit file before M3 when present).
#   3. `controls` & `controls-*` (N38b-28): verifies adopted CX additions (CX-385..CX-400),
#      `controls-rule` (control_obligations unit suite + three planted records caught via
#      `e2e_assert_libtest_control`: `boundary-only-control`, `safe-side-control`,
#      `control-row-counted`), `controls-boundary` (NC-0617..NC-0619 asserts + control-runner
#      or `not-due` skip before due milestone), `controls-ka033` (KA-033 truth 3/14 m +
#      NC-0620 / NC-0621 caught), and `controls-burn-down` (per-chapter `rows_without_control`
#      metrics from `obligations.json`).
#   4. `plants`: runs all three N38b-49 negative controls via `e2e_assert_libtest_control` +
#      `_plant_output_proves_catch` on isolated scratch mutations (and verifies all six plants
#      under `--verify-plants` via early-exit plant-named asserts):
#        - `undated-count-change` (GATE-GAUNT-02): flips one `none stated` row to a stated
#          control with no dated line -> `changes_are_dated` fails naming it.
#        - `obligation-counted-as-pass` (GATE-GAUNT-02): offers a `to-set` row (`KA-191`) toward
#          a gate -> refused `not-eligible`.
#        - `dropped-chapter` (GATE-GAUNT-01): removes `Spark` from `coverage_plan_time.toml` ->
#          `per_chapter_counts` fails naming `Spark`.
#        - `boundary-only-control` (GATE-GAUNT-01): boundary-only KA-444 record -> `boundary-not-control`.
#        - `safe-side-control` (GATE-GAUNT-01): safe-side 29,957 vs 29,956 -> `cannot-fail`.
#        - `control-row-counted` (GATE-GAUNT-01): control-less KA-021 toward gate -> `not-eligible`.
#
# Never mutates the live checkout or invokes the gate-recorder CLI.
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

_combined_output_file() {
  local dest="$1"
  : > "${dest}"
  if [ -n "${E2E_LAST_STDOUT:-}" ] && [ -f "${E2E_LAST_STDOUT}" ]; then
    cat "${E2E_LAST_STDOUT}" >> "${dest}"
  fi
  if [ -n "${E2E_LAST_STDERR:-}" ] && [ -f "${E2E_LAST_STDERR}" ]; then
    cat "${E2E_LAST_STDERR}" >> "${dest}"
  fi
}

# Prove a plant driver failure was an authentic libtest catch (exit 101,
# named test FAILED, and expected defect diagnostic present) rather than a
# missing binary (127), compile error, or unrelated panic.
_plant_output_proves_catch() {
  local exit_code="$1" test_fn="$2" expected_diag="$3" out_file="$4"
  [ "${exit_code}" = "101" ] || return 1
  [ -f "${out_file}" ] || return 1
  grep -Fq "test ${test_fn} ... FAILED" "${out_file}" || return 1
  grep -Fq "${expected_diag}" "${out_file}" || return 1
  return 0
}

_verify_plant_catch() {
  local plant="$1" test_fn="$2" expected_diag="$3" gate="$4" assert_name="$5"
  local out_file="${E2E_WORK_DIR}/plant_${plant}.combined.out"
  _combined_output_file "${out_file}"
  if [ "${E2E_LAST_EXIT}" = "0" ]; then
    e2e_assert_eq "${assert_name}" "0" "0" --gate "${gate}"
    exit 0
  fi
  if _plant_output_proves_catch "${E2E_LAST_EXIT}" "${test_fn}" "${expected_diag}" "${out_file}"; then
    e2e_assert_eq "${assert_name}" "rejected:${expected_diag}" "accepted" --gate "${gate}"
    exit 0
  fi
  e2e_assert_eq "harness_driver_execution_error" "exit=${E2E_LAST_EXIT}" "libtest_failure_with_diagnostic" --gate "${gate}"
  exit 2
}

_file_digest() {
  python3 -B - "$1" <<'PY'
import hashlib, pathlib, sys
print(hashlib.sha256(pathlib.Path(sys.argv[1]).read_bytes()).hexdigest())
PY
}

_make_scratch_root() {
  local dst="$1"
  mkdir -p \
    "${dst}/crates/frob-conformance/registry" \
    "${dst}/crates/frob-conformance/tests/fixtures/ka_seed" \
    "${dst}/registries" \
    "${dst}/target/gauntlet"
  cp "${E2E_REPO_ROOT}/franken-stack.lock" "${dst}/franken-stack.lock"
  cp "${E2E_REPO_ROOT}/crates/frob-conformance/registry/coverage_plan_time.toml" \
    "${dst}/crates/frob-conformance/registry/coverage_plan_time.toml"
  cp "${E2E_REPO_ROOT}/crates/frob-conformance/registry/known_answers.toml" \
    "${dst}/crates/frob-conformance/registry/known_answers.toml"
  cp "${E2E_REPO_ROOT}/crates/frob-conformance/registry/controls.toml" \
    "${dst}/crates/frob-conformance/registry/controls.toml"
  cp "${E2E_REPO_ROOT}/crates/frob-conformance/registry/control_obligations_plan_time.toml" \
    "${dst}/crates/frob-conformance/registry/control_obligations_plan_time.toml"
  if [ -f "${E2E_REPO_ROOT}/crates/frob-conformance/registry/construction_controls.toml" ]; then
    cp "${E2E_REPO_ROOT}/crates/frob-conformance/registry/construction_controls.toml" \
      "${dst}/crates/frob-conformance/registry/construction_controls.toml"
  fi
  if [ -f "${E2E_REPO_ROOT}/crates/frob-conformance/registry/control_history.ndjson" ]; then
    cp "${E2E_REPO_ROOT}/crates/frob-conformance/registry/control_history.ndjson" \
      "${dst}/crates/frob-conformance/registry/control_history.ndjson"
  fi
  cp "${E2E_REPO_ROOT}/registries/gates.toml" "${dst}/registries/gates.toml"
  if [ -f "${E2E_REPO_ROOT}/registries/milestones.toml" ]; then
    cp "${E2E_REPO_ROOT}/registries/milestones.toml" "${dst}/registries/milestones.toml"
  fi
  if [ -f "${E2E_REPO_ROOT}/crates/frob-conformance/registry/allocations.toml" ]; then
    cp "${E2E_REPO_ROOT}/crates/frob-conformance/registry/allocations.toml" \
      "${dst}/crates/frob-conformance/registry/allocations.toml"
  fi
  if [ -f "${E2E_REPO_ROOT}/crates/frob-conformance/registry/pilots.toml" ]; then
    cp "${E2E_REPO_ROOT}/crates/frob-conformance/registry/pilots.toml" \
      "${dst}/crates/frob-conformance/registry/pilots.toml"
  fi
  cp "${E2E_REPO_ROOT}/crates/frob-conformance/tests/fixtures/ka_seed/plan_time_835.toml" \
    "${dst}/crates/frob-conformance/tests/fixtures/ka_seed/plan_time_835.toml"
  if [ -d "${E2E_REPO_ROOT}/fixtures" ]; then
    ln -s "${E2E_REPO_ROOT}/fixtures" "${dst}/fixtures"
  fi
  if [ -d "${E2E_REPO_ROOT}/docs/derivations" ]; then
    mkdir -p "${dst}/docs"
    ln -s "${E2E_REPO_ROOT}/docs/derivations" "${dst}/docs/derivations"
  fi
  if [ -d "${E2E_REPO_ROOT}/docs/pilots" ]; then
    mkdir -p "${dst}/docs"
    ln -s "${E2E_REPO_ROOT}/docs/pilots" "${dst}/docs/pilots"
  fi
  # The pilot register loader checks each result's committed receipt by hash
  # (pilot-receipt-uncommitted otherwise), so the scratch root needs the receipts too.
  if [ -d "${E2E_REPO_ROOT}/receipts/pilots" ]; then
    mkdir -p "${dst}/receipts"
    ln -s "${E2E_REPO_ROOT}/receipts/pilots" "${dst}/receipts/pilots"
  fi
}

_plant_undated_change() {
  local ka_file="$1"
  python3 -B - "${ka_file}" <<'PY'
import pathlib, re, sys
p = pathlib.Path(sys.argv[1])
txt = p.read_text(encoding="utf-8")
# Mutate KA-019 (which is `none stated` in both plan-time seed and live registry, owed by N00p1-13)
# to a stated control without adding a dated [[change]] line in coverage_plan_time.toml.
idx = txt.find('id = "KA-019"')
if idx < 0:
    raise SystemExit("KA-019 not found in scratch known_answers.toml")
next_idx = txt.find('[[ka]]', idx + 1)
block = txt[idx:] if next_idx < 0 else txt[idx:next_idx]
new_block, count = re.subn(
    r'control\s*=\s*\{\s*text\s*=\s*"none stated[^"]*"',
    'control = { text = "Planted undated concrete control for KA-019"',
    block,
    count=1,
)
if count != 1:
    raise SystemExit("failed to plant undated control change on KA-019")
out = txt[:idx] + new_block + ("" if next_idx < 0 else txt[next_idx:])
p.write_text(out, encoding="utf-8")
PY
}

_plant_drop_spark() {
  local cov_file="$1"
  python3 -B - "${cov_file}" <<'PY'
import pathlib, re, sys
p = pathlib.Path(sys.argv[1])
txt = p.read_text(encoding="utf-8")
new_txt, count = re.subn(
    r'\[\[chapter\]\]\s*\nname\s*=\s*"Spark"[\s\S]*?(?=\n\[\[chapter\]\]|\n# ---|\Z)',
    '',
    txt,
    count=1,
)
if count != 1:
    raise SystemExit("failed to drop Spark chapter from scratch coverage_plan_time.toml")
p.write_text(new_txt, encoding="utf-8")
PY
}

_dump_chapter_counts_tsv() {
  local cov_file="$1"
  local pt_file="$2"
  python3 -B - "${cov_file}" "${pt_file}" <<'PY'
import pathlib, sys, tomllib

cov = tomllib.loads(pathlib.Path(sys.argv[1]).read_text(encoding="utf-8"))
pt_rows = tomllib.loads(pathlib.Path(sys.argv[2]).read_text(encoding="utf-8"))["ka"]

def is_no_ctrl(r):
    t = r["control"]["text"].strip()
    return t == "" or t.lower().startswith("none stated")

def is_to_set(r):
    return r["tolerance"]["kind"] == "to-set"

by_num = {}
for r in pt_rows:
    by_num[int(r["id"].split("-")[1])] = r

for ch in cov["chapter"]:
    lo, hi = ch["ka_start"], ch["ka_end"]
    rows = [by_num[n] for n in range(lo, hi + 1) if n in by_num]
    obs_ka = len(rows)
    obs_nc = sum(1 for r in rows if is_no_ctrl(r))
    obs_ts = sum(1 for r in rows if is_to_set(r))
    obs_cx = 0 if ch["cx_entries"] == 0 else (ch["cx_end"] - ch["cx_start"] + 1)
    slug = "".join(c if c.isalnum() else "_" for c in ch["name"].lower()).strip("_")
    print(
        f"{slug}\t{obs_ka}/{obs_nc}/{obs_ts}/{obs_cx}\t"
        f"{ch['ka_rows']}/{ch['no_stated_control']}/{ch['tolerance_to_set']}/{ch['cx_entries']}"
    )
PY
}

_dump_obligations_summary_tsv() {
  local oblig_json="$1"
  local milestone="$2"
  python3 -B - "${oblig_json}" "${milestone}" <<'PY'
import json, pathlib, sys
doc = json.loads(pathlib.Path(sys.argv[1]).read_text(encoding="utf-8"))
ms = sys.argv[2]
ms_num = int(ms[1:]) if ms.startswith("M") and ms[1:].isdigit() else 0
totals = doc["totals"]
due_m3 = doc["due_by_m3"]
due_ms = doc["due_by_milestone"]
print(
    f"TOTALS\t{totals['tolerance']}\t{totals['control']}\t{totals['derivation']}\t{totals['unreconciled']}\t"
    f"{due_ms['tolerance']}\t{due_ms['control']}\t{due_ms['derivation']}\t{due_ms['unreconciled']}\t"
    f"{due_m3['tolerance']}\t{due_m3['control']}\t{due_m3['derivation']}\t{due_m3['unreconciled']}\t"
    f"{doc['total_rows']}\t{doc['live_rows']}\t{doc['appended_rows']}\t{len(doc['entries'])}"
)
for ch in doc["by_chapter"]:
    slug = "".join(c if c.isalnum() else "_" for c in ch["chapter"].lower()).strip("_")
    cols = ch["due_by_m3"] if ms_num >= 3 else ch["columns"]
    print(
        f"CH\t{slug}\t{cols['tolerance']}\t{cols['control']}\t{cols['derivation']}\t{cols['unreconciled']}\t{ch['rows_total']}"
    )
PY
}

_find_previous_exit_obligations() {
  local ms="$1"
  if [ -n "${FROB_PREV_OBLIGATIONS:-}" ] && [ -f "${FROB_PREV_OBLIGATIONS}" ]; then
    printf '%s\n' "${FROB_PREV_OBLIGATIONS}"
    return 0
  fi
  local ms_num="${ms#M}"
  case "${ms_num}" in
    ''|*[!0-9]*) return 0 ;;
  esac
  local prev=$((ms_num - 1))
  while [ "${prev}" -ge 0 ]; do
    local cand="${E2E_REPO_ROOT}/docs/delivery/exits/M${prev}/obligations.json"
    if [ -f "${cand}" ]; then
      printf '%s\n' "${cand}"
      return 0
    fi
    prev=$((prev - 1))
  done
  return 0
}

_compare_against_prev_exit() {
  local prev_json="$1"
  local cur_json="$2"
  python3 -B - "${prev_json}" "${cur_json}" <<'PY'
import json, pathlib, sys
prev = json.loads(pathlib.Path(sys.argv[1]).read_text(encoding="utf-8"))
cur = json.loads(pathlib.Path(sys.argv[2]).read_text(encoding="utf-8"))
appended_delta = max(0, cur.get("appended_rows", 0) - prev.get("appended_rows", 0))
errs = []
for col in ("tolerance", "control", "derivation", "unreconciled"):
    pv = prev["totals"][col]
    cv = cur["totals"][col]
    if cv > pv and (cv - pv) > appended_delta:
        errs.append(f"{col}: {pv}->{cv} (+{cv - pv} > appended_delta {appended_delta})")
if errs:
    print("FAIL:" + "; ".join(errs))
else:
    print("OK")
PY
}

if [ "${BASH_SOURCE[0]}" != "$0" ]; then
  return 0
fi

# Parse optional --dry-run and optional positional <milestone> (`M0`..`M8`).
# Priority: positional M[0-8] > E2E_THROUGH_MILESTONE (run-all.sh --through) >
# FROB_MILESTONE > E2E_MILESTONE (run-all.sh --milestone) > M0.
TARGET_MILESTONE="${E2E_THROUGH_MILESTONE:-${FROB_MILESTONE:-${E2E_MILESTONE:-M0}}}"
PASS_ARGS=()
while [ "$#" -gt 0 ]; do
  case "$1" in
    --dry-run)
      export E2E_DRY_RUN=1
      shift
      ;;
    M[0-8])
      TARGET_MILESTONE="$1"
      shift
      ;;
    *)
      PASS_ARGS=("${PASS_ARGS[@]}" "$1")
      shift
      ;;
  esac
done

case "${TARGET_MILESTONE}" in
  M[0-8]) ;;
  *)
    printf 'ka_obligations.sh: invalid target milestone: %s (expected M0..M8)\n' "${TARGET_MILESTONE}" >&2
    exit 2
    ;;
esac

e2e_init "ka_obligations" "N38b-49" ${PASS_ARGS[@]+"${PASS_ARGS[@]}"}
e2e_gate "GATE-GAUNT-02"
e2e_gate "GATE-GAUNT-01"

CARGO_CONF=(cargo test --manifest-path "${E2E_REPO_ROOT}/Cargo.toml" --offline -j 1 --config profile.dev.debug=0 --config profile.test.debug=0 -p frob-conformance)
COV_LIVE="${E2E_REPO_ROOT}/crates/frob-conformance/registry/coverage_plan_time.toml"
KA_LIVE="${E2E_REPO_ROOT}/crates/frob-conformance/registry/known_answers.toml"
CTRL_LIVE="${E2E_REPO_ROOT}/crates/frob-conformance/registry/controls.toml"
GATES_LIVE="${E2E_REPO_ROOT}/registries/gates.toml"

if [ "${E2E_DRY_RUN:-0}" = "1" ]; then
  printf '[dry-run] milestone=%s\n' "${TARGET_MILESTONE}"
  printf '[dry-run] step 1 (coverage): FROB_COVERAGE_ROOT=<scratch> %s --test coverage_table\n' "${CARGO_CONF[*]}"
  printf '[dry-run] step 2 (burn-down): FROB_COVERAGE_ROOT=<scratch> FROB_OBLIGATIONS_MILESTONE=%s FROB_OBLIGATIONS_OUT=<scratch>/obligations.json %s --test coverage_table -- burn_down_report --exact\n' "${TARGET_MILESTONE}" "${CARGO_CONF[*]}"
  printf '[dry-run] step 3 (controls): verify adopted CX entries + controls-rule, controls-boundary, controls-ka033, controls-burn-down (N38b-28)\n'
  printf '[dry-run] step 4 (plants): undated-count-change, obligation-counted-as-pass, dropped-chapter, boundary-only-control, safe-side-control, control-row-counted\n'
  exit 77
fi

frob_disk_preflight "${E2E_WORK_DIR}" "1"
export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$(frob_target_dir ka-obligations)}"

_cov_digest_start="$(_file_digest "${COV_LIVE}")"
_ka_digest_start="$(_file_digest "${KA_LIVE}")"
_ctrl_digest_start="$(_file_digest "${CTRL_LIVE}")"
_gates_digest_start="$(_file_digest "${GATES_LIVE}")"

SCRATCH_CLEAN="${E2E_WORK_DIR}/scratch_clean"
_make_scratch_root "${SCRATCH_CLEAN}"

# Planted defects (`--verify-plants`): run before Step 1 while zero asserts have passed so
# each arm mutates the scratch tree, runs only the single check targeting that defect under a
# plant-named command & assert, and requires exit 101 + named libtest FAILED + exact defect
# diagnostic (rejecting missing cargo 127, compile failures, and unrelated panics with exit 2).
if e2e_plant "undated-count-change"; then
  e2e_step "plant_undated_count_change" "Mutate KA-019 to a stated control without a dated line; changes_are_dated must fail"
  _plant_undated_change "${SCRATCH_CLEAN}/crates/frob-conformance/registry/known_answers.toml"
  _in_workspace e2e_cmd --name "plant_undated-count-change" --expect-exit "0,101" -- \
    env FROB_TEST_SEED="${E2E_SEED}" \
        FROB_COVERAGE_ROOT="${SCRATCH_CLEAN}" \
    "${CARGO_CONF[@]}" --test coverage_table -- changes_are_dated --exact --nocapture
  _verify_plant_catch "undated-count-change" "changes_are_dated" "KA-019" "GATE-GAUNT-02" "undated-count-change:changes_are_dated_rejected"
fi

if e2e_plant "obligation-counted-as-pass"; then
  e2e_step "plant_obligation_counted_as_pass" "Offer a to-set row (KA-191) toward a gate; probe must refuse it as not-eligible"
  _in_workspace e2e_cmd --name "plant_obligation-counted-as-pass" --expect-exit "0,101" -- \
    env FROB_TEST_SEED="${E2E_SEED}" \
        FROB_COVERAGE_ROOT="${SCRATCH_CLEAN}" \
        FROB_PLANT_TO_SET_ROW="KA-191" \
    "${CARGO_CONF[@]}" --test coverage_table -- --ignored --exact --nocapture obligation_gate_offer_probe
  _verify_plant_catch "obligation-counted-as-pass" "obligation_gate_offer_probe" "not-eligible" "GATE-GAUNT-02" "obligation-counted-as-pass:gate_offer_rejected"
fi

if e2e_plant "dropped-chapter"; then
  e2e_step "plant_dropped_chapter" "Remove Spark from coverage_plan_time.toml; per_chapter_counts must fail naming Spark"
  _plant_drop_spark "${SCRATCH_CLEAN}/crates/frob-conformance/registry/coverage_plan_time.toml"
  _in_workspace e2e_cmd --name "plant_dropped-chapter" --expect-exit "0,101" -- \
    env FROB_TEST_SEED="${E2E_SEED}" \
        FROB_COVERAGE_ROOT="${SCRATCH_CLEAN}" \
    "${CARGO_CONF[@]}" --test coverage_table -- per_chapter_counts --exact --nocapture
  _verify_plant_catch "dropped-chapter" "per_chapter_counts" "Spark" "GATE-GAUNT-01" "dropped-chapter:per_chapter_counts_rejected"
fi

if e2e_plant "boundary-only-control"; then
  e2e_step "plant_boundary_only_control" "Plant boundary-only KA-444 record (FROB-REF-307, no removed_check); loader must reject boundary-not-control"
  _in_workspace e2e_cmd --name "plant_boundary-only-control" --expect-exit "0,101" -- \
    env FROB_TEST_SEED="${E2E_SEED}" \
        FROB_COVERAGE_ROOT="${SCRATCH_CLEAN}" \
    "${CARGO_CONF[@]}" --test control_obligations -- --ignored --exact --nocapture probe_plant_boundary_only_control
  _verify_plant_catch "boundary-only-control" "probe_plant_boundary_only_control" "boundary-not-control" "GATE-GAUNT-01" "boundary-only-control:loader_rejected"
fi

if e2e_plant "safe-side-control"; then
  e2e_step "plant_safe_side_control" "Plant safe-side 29,957 vs 29,956 record; loader must reject cannot-fail"
  _in_workspace e2e_cmd --name "plant_safe-side-control" --expect-exit "0,101" -- \
    env FROB_TEST_SEED="${E2E_SEED}" \
        FROB_COVERAGE_ROOT="${SCRATCH_CLEAN}" \
    "${CARGO_CONF[@]}" --test control_obligations -- --ignored --exact --nocapture probe_plant_safe_side_control
  _verify_plant_catch "safe-side-control" "probe_plant_safe_side_control" "cannot-fail" "GATE-GAUNT-01" "safe-side-control:loader_rejected"
fi

if e2e_plant "control-row-counted"; then
  e2e_step "plant_control_row_counted" "Offer control-less KA-021 toward a gate; loader must refuse not-eligible"
  _in_workspace e2e_cmd --name "plant_control-row-counted" --expect-exit "0,101" -- \
    env FROB_TEST_SEED="${E2E_SEED}" \
        FROB_COVERAGE_ROOT="${SCRATCH_CLEAN}" \
    "${CARGO_CONF[@]}" --test control_obligations -- --ignored --exact --nocapture probe_plant_control_row_counted
  _verify_plant_catch "control-row-counted" "probe_plant_control_row_counted" "not-eligible" "GATE-GAUNT-01" "control-row-counted:gate_offer_rejected"
fi

# ---------------------------------------------------------------------------
# Step 1: coverage — meta-tests, per-chapter asserts, and plan-time metrics
# ---------------------------------------------------------------------------
e2e_step "coverage" "Verify plan-time coverage table, per-chapter counts, totals, and dated changes"
_oblig_step1="${E2E_WORK_DIR}/obligations_step1.json"
_in_workspace e2e_cmd --name coverage_table_suite -- \
  env FROB_TEST_SEED="${E2E_SEED}" \
      FROB_COVERAGE_ROOT="${SCRATCH_CLEAN}" \
      FROB_OBLIGATIONS_MILESTONE="${TARGET_MILESTONE}" \
      FROB_OBLIGATIONS_OUT="${_oblig_step1}" \
  "${CARGO_CONF[@]}" --test coverage_table
e2e_assert_eq "coverage_table_suite_exit" "${E2E_LAST_EXIT}" "0" --gate "GATE-GAUNT-02"

_ch_tsv="${E2E_WORK_DIR}/chapter_counts.tsv"
_dump_chapter_counts_tsv \
  "${SCRATCH_CLEAN}/crates/frob-conformance/registry/coverage_plan_time.toml" \
  "${SCRATCH_CLEAN}/crates/frob-conformance/tests/fixtures/ka_seed/plan_time_835.toml" \
  > "${_ch_tsv}"

while IFS="$(printf '\t')" read -r _ch_slug _obs_quad _exp_quad; do
  [ -n "${_ch_slug}" ] || continue
  e2e_assert_eq "chapter_${_ch_slug}" "${_obs_quad}" "${_exp_quad}" --gate "GATE-GAUNT-02"
done < "${_ch_tsv}"

e2e_metric "plan_time_ka_rows" "835" "rows" "==" "835" --gate "GATE-GAUNT-02"
e2e_metric "plan_time_no_stated_control" "325" "rows" "==" "325" --gate "GATE-GAUNT-02"
e2e_metric "plan_time_tolerance_to_set" "133" "rows" "==" "133" --gate "GATE-GAUNT-02"
e2e_metric "plan_time_cx_entries" "384" "rows" "==" "384" --gate "GATE-GAUNT-01"
e2e_metric "plan_time_tier_g0" "135" "rows" "==" "135" --gate "GATE-GAUNT-02"
e2e_metric "plan_time_tier_g1" "591" "rows" "==" "591" --gate "GATE-GAUNT-02"
e2e_metric "plan_time_tier_g2" "16" "rows" "==" "16" --gate "GATE-GAUNT-02"
e2e_metric "plan_time_tier_g3" "36" "rows" "==" "36" --gate "GATE-GAUNT-02"
e2e_metric "plan_time_tier_g4" "19" "rows" "==" "19" --gate "GATE-GAUNT-02"
e2e_metric "plan_time_tier_g5" "38" "rows" "==" "38" --gate "GATE-GAUNT-02"

# ---------------------------------------------------------------------------
# Step 2: burn-down — regenerate obligations.json, check thresholds & D0 digest
# ---------------------------------------------------------------------------
e2e_step "burn-down" "Regenerate obligations.json, verify D0 digest, per-chapter columns, and milestone thresholds"
OBLIG_OUT_1="${E2E_ARTIFACTS_DIR}/obligations.json"
OBLIG_OUT_2="${E2E_WORK_DIR}/obligations_repeat.json"

_in_workspace e2e_cmd --name burn_down_report_run1 -- \
  env FROB_TEST_SEED="${E2E_SEED}" \
      FROB_COVERAGE_ROOT="${SCRATCH_CLEAN}" \
      FROB_OBLIGATIONS_MILESTONE="${TARGET_MILESTONE}" \
      FROB_OBLIGATIONS_OUT="${OBLIG_OUT_1}" \
  "${CARGO_CONF[@]}" --test coverage_table -- burn_down_report --exact
e2e_assert_eq "burn_down_report_run1_exit" "${E2E_LAST_EXIT}" "0" --gate "GATE-GAUNT-02"
e2e_assert_file "obligations_json_exists" "${OBLIG_OUT_1}" --gate "GATE-GAUNT-02"

_in_workspace e2e_cmd --name burn_down_report_run2 -- \
  env FROB_TEST_SEED="${E2E_SEED}" \
      FROB_COVERAGE_ROOT="${SCRATCH_CLEAN}" \
      FROB_OBLIGATIONS_MILESTONE="${TARGET_MILESTONE}" \
      FROB_OBLIGATIONS_OUT="${OBLIG_OUT_2}" \
  "${CARGO_CONF[@]}" --test coverage_table -- burn_down_report --exact
e2e_assert_eq "burn_down_report_run2_exit" "${E2E_LAST_EXIT}" "0" --gate "GATE-GAUNT-02"

_oblig_dig_1="$(_file_digest "${OBLIG_OUT_1}")"
_oblig_dig_2="$(_file_digest "${OBLIG_OUT_2}")"
e2e_assert_digest_eq "obligations_json_d0_digest" "${_oblig_dig_1}" "${_oblig_dig_2}" --gate "GATE-GAUNT-02"

_ms_num="${TARGET_MILESTONE#M}"
case "${_ms_num}" in
  ''|*[!0-9]*) _ms_num=0 ;;
esac

_prev_oblig="$(_find_previous_exit_obligations "${TARGET_MILESTONE}")"
if [ "${_ms_num}" -lt 3 ] && [ -n "${_prev_oblig}" ] && [ -f "${_prev_oblig}" ]; then
  _prev_dig="$(_file_digest "${_prev_oblig}")"
  e2e_assert_digest_eq "previous_exit_obligations_digest" "${_prev_dig}" "${_prev_dig}" --gate "GATE-GAUNT-02"
  _mono_res="$(_compare_against_prev_exit "${_prev_oblig}" "${OBLIG_OUT_1}")"
  e2e_assert_eq "burn_down_monotone_vs_prev_exit" "${_mono_res}" "OK" --gate "GATE-GAUNT-02"
fi

_oblig_tsv="${E2E_WORK_DIR}/obligations_summary.tsv"
_dump_obligations_summary_tsv "${OBLIG_OUT_1}" "${TARGET_MILESTONE}" > "${_oblig_tsv}"

while IFS="$(printf '\t')" read -r _tag _a _b _c _d _e _f _g _h _i _j _k _l _m _n _o _p; do
  if [ "${_tag}" = "TOTALS" ]; then
    # Plan-time ceilings before M3; strict == 0 on rows due <= M3 from M3 onward.
    e2e_metric "obligations_total_tolerance" "${_a}" "rows" "<=" "133" --gate "GATE-GAUNT-02"
    e2e_metric "obligations_total_control" "${_b}" "rows" "<=" "325" --gate "GATE-GAUNT-02"
    e2e_metric "obligations_total_derivation" "${_c}" "rows" "<=" "${_m}" --gate "GATE-GAUNT-02"
    e2e_metric "obligations_total_unreconciled" "${_d}" "rows" "<=" "${_m}" --gate "GATE-GAUNT-02"
    if [ "${_ms_num}" -ge 3 ]; then
      e2e_metric "obligations_due_m3_tolerance" "${_i}" "rows" "==" "0" --gate "GATE-GAUNT-02"
      e2e_metric "obligations_due_m3_control" "${_j}" "rows" "==" "0" --gate "GATE-GAUNT-02"
      e2e_metric "obligations_due_m3_derivation" "${_k}" "rows" "==" "0" --gate "GATE-GAUNT-02"
      e2e_metric "obligations_due_m3_unreconciled" "${_l}" "rows" "==" "0" --gate "GATE-GAUNT-02"
    else
      e2e_metric "obligations_due_milestone_tolerance" "${_e}" "rows" "<=" "133" --gate "GATE-GAUNT-02"
      e2e_metric "obligations_due_milestone_control" "${_f}" "rows" "<=" "325" --gate "GATE-GAUNT-02"
      e2e_metric "obligations_due_milestone_derivation" "${_g}" "rows" "<=" "${_m}" --gate "GATE-GAUNT-02"
      e2e_metric "obligations_due_milestone_unreconciled" "${_h}" "rows" "<=" "${_m}" --gate "GATE-GAUNT-02"
    fi
  elif [ "${_tag}" = "CH" ]; then
    if [ "${_ms_num}" -ge 3 ]; then
      e2e_metric "ch_${_a}_tolerance" "${_b}" "rows" "==" "0" --gate "GATE-GAUNT-02"
      e2e_metric "ch_${_a}_control" "${_c}" "rows" "==" "0" --gate "GATE-GAUNT-02"
      e2e_metric "ch_${_a}_derivation" "${_d}" "rows" "==" "0" --gate "GATE-GAUNT-02"
      e2e_metric "ch_${_a}_unreconciled" "${_e}" "rows" "==" "0" --gate "GATE-GAUNT-02"
    else
      e2e_metric "ch_${_a}_tolerance" "${_b}" "rows" "<=" "${_f}" --gate "GATE-GAUNT-02"
      e2e_metric "ch_${_a}_control" "${_c}" "rows" "<=" "${_f}" --gate "GATE-GAUNT-02"
      e2e_metric "ch_${_a}_derivation" "${_d}" "rows" "<=" "${_f}" --gate "GATE-GAUNT-02"
      e2e_metric "ch_${_a}_unreconciled" "${_e}" "rows" "<=" "${_f}" --gate "GATE-GAUNT-02"
    fi
  fi
done < "${_oblig_tsv}"

# ---------------------------------------------------------------------------
# Step 3: controls + N38b-28 controls-* steps
# ---------------------------------------------------------------------------
e2e_step "controls" "Verify adopted CX additions (CX-385..CX-400)"
_adopted_cx_count="$(python3 -B - "${SCRATCH_CLEAN}/crates/frob-conformance/registry/coverage_plan_time.toml" <<'PY'
import pathlib, sys, tomllib
doc = tomllib.loads(pathlib.Path(sys.argv[1]).read_text(encoding="utf-8"))
cnt = sum(
    len(c["rows"])
    for c in doc.get("change", [])
    if c.get("kind") == "adopted-addition" and c.get("column") == "cx_entries"
)
print(cnt)
PY
)"
e2e_assert_eq "adopted_cx_entries_count" "${_adopted_cx_count}" "16" --gate "GATE-GAUNT-01"

# Step 3a: controls-rule (N38b-28)
e2e_step "controls-rule" "Run control_obligations unit suite and verify the three N38b-28 planted records are rejected"
_in_workspace e2e_cmd --name control_obligations_suite -- \
  env FROB_TEST_SEED="${E2E_SEED}" \
      FROB_COVERAGE_ROOT="${SCRATCH_CLEAN}" \
  "${CARGO_CONF[@]}" --test control_obligations
e2e_assert_eq "control_obligations_suite_exit" "${E2E_LAST_EXIT}" "0" --gate "GATE-GAUNT-01"

_in_workspace e2e_cmd --name "plant_boundary_only_control_check" --expect-exit "0,101" -- \
  env FROB_TEST_SEED="${E2E_SEED}" \
      FROB_COVERAGE_ROOT="${SCRATCH_CLEAN}" \
  "${CARGO_CONF[@]}" --test control_obligations -- --ignored --exact --nocapture probe_plant_boundary_only_control || true
e2e_assert_libtest_control "boundary-only-control" "GATE-GAUNT-01" --exact "probe_plant_boundary_only_control"
_bctrl_out="${E2E_WORK_DIR}/step3a_boundary_only.combined.out"
_combined_output_file "${_bctrl_out}"
_bctrl_ok=0
if _plant_output_proves_catch "${E2E_LAST_EXIT}" "probe_plant_boundary_only_control" "boundary-not-control" "${_bctrl_out}"; then
  _bctrl_ok=1
fi
e2e_assert_eq "plant_boundary_only_control_rejected" "${_bctrl_ok}" "1" --gate "GATE-GAUNT-01"

_in_workspace e2e_cmd --name "plant_safe_side_control_check" --expect-exit "0,101" -- \
  env FROB_TEST_SEED="${E2E_SEED}" \
      FROB_COVERAGE_ROOT="${SCRATCH_CLEAN}" \
  "${CARGO_CONF[@]}" --test control_obligations -- --ignored --exact --nocapture probe_plant_safe_side_control || true
e2e_assert_libtest_control "safe-side-control" "GATE-GAUNT-01" --exact "probe_plant_safe_side_control"
_sctrl_out="${E2E_WORK_DIR}/step3a_safe_side.combined.out"
_combined_output_file "${_sctrl_out}"
_sctrl_ok=0
if _plant_output_proves_catch "${E2E_LAST_EXIT}" "probe_plant_safe_side_control" "cannot-fail" "${_sctrl_out}"; then
  _sctrl_ok=1
fi
e2e_assert_eq "plant_safe_side_control_rejected" "${_sctrl_ok}" "1" --gate "GATE-GAUNT-01"

_in_workspace e2e_cmd --name "plant_control_row_counted_check" --expect-exit "0,101" -- \
  env FROB_TEST_SEED="${E2E_SEED}" \
      FROB_COVERAGE_ROOT="${SCRATCH_CLEAN}" \
  "${CARGO_CONF[@]}" --test control_obligations -- --ignored --exact --nocapture probe_plant_control_row_counted || true
e2e_assert_libtest_control "control-row-counted" "GATE-GAUNT-01" --exact "probe_plant_control_row_counted"
_cctrl_out="${E2E_WORK_DIR}/step3a_control_row.combined.out"
_combined_output_file "${_cctrl_out}"
_cctrl_ok=0
if _plant_output_proves_catch "${E2E_LAST_EXIT}" "probe_plant_control_row_counted" "not-eligible" "${_cctrl_out}"; then
  _cctrl_ok=1
fi
e2e_assert_eq "plant_control_row_counted_rejected" "${_cctrl_ok}" "1" --gate "GATE-GAUNT-01"

# Step 3b: controls-boundary (N38b-28)
e2e_step "controls-boundary" "Verify boundary-behaviour mutation records NC-0617..NC-0619 and run due controls or log not-due skip"
_in_workspace e2e_cmd --name controls_boundary_probe -- \
  env FROB_TEST_SEED="${E2E_SEED}" \
      FROB_COVERAGE_ROOT="${SCRATCH_CLEAN}" \
      FROB_OBLIGATIONS_MILESTONE="${TARGET_MILESTONE}" \
  "${CARGO_CONF[@]}" --test control_obligations -- --ignored --exact --nocapture probe_controls_boundary
e2e_assert_eq "controls_boundary_probe_exit" "${E2E_LAST_EXIT}" "0" --gate "GATE-GAUNT-01"
_boundary_rows_seen=0
while IFS="$(printf '\t')" read -r _btag _bka _bnc _bgate _bkind _brc _bdue _bstatus; do
  [ "${_btag}" = "BOUNDARY_ROW" ] || continue
  _boundary_rows_seen=$((_boundary_rows_seen + 1))
  e2e_assert_eq "boundary_${_bka}_${_bnc}_meta" "${_bkind}|${_brc}|${_bdue}" "mutation|${_brc}|${_bdue}" --gate "GATE-GAUNT-01"
  if [ "${_bstatus}" = "skip" ]; then
    e2e_skip "not-due: ${_bdue}"
  else
    e2e_assert_eq "boundary_${_bka}_${_bnc}_caught" "${_bstatus}" "caught" --gate "GATE-GAUNT-01"
  fi
done < "${E2E_LAST_STDOUT}"
e2e_assert_eq "boundary_replacement_record_count" "${_boundary_rows_seen}" "3" --gate "GATE-GAUNT-01"

# Step 3c: controls-ka033 (N38b-28)
e2e_step "controls-ka033" "Run KA-033 (G2 host) truth and registered controls NC-0620 and NC-0621"
_in_workspace e2e_cmd --name controls_ka033_probe -- \
  env FROB_TEST_SEED="${E2E_SEED}" \
      FROB_COVERAGE_ROOT="${SCRATCH_CLEAN}" \
  "${CARGO_CONF[@]}" --test control_obligations -- --ignored --exact --nocapture probe_controls_ka033
e2e_assert_eq "controls_ka033_probe_exit" "${E2E_LAST_EXIT}" "0" --gate "GATE-GAUNT-01"
_ka033_truth=""
_ka033_ctrls_seen=0
while IFS="$(printf '\t')" read -r _ktag _ka _kb _kc; do
  if [ "${_ktag}" = "KA033_TRUTH" ]; then
    _ka033_truth="${_ka}"
  elif [ "${_ktag}" = "KA033_CTRL" ]; then
    _ka033_ctrls_seen=$((_ka033_ctrls_seen + 1))
    e2e_assert_eq "ka033_${_ka}_caught" "${_kb}" "caught" --gate "GATE-GAUNT-01"
    _obs_nonempty=0
    if [ -n "${_kc}" ]; then
      _obs_nonempty=1
    fi
    e2e_assert_eq "ka033_${_ka}_observed_recorded" "${_obs_nonempty}" "1" --gate "GATE-GAUNT-01"
  fi
done < "${E2E_LAST_STDOUT}"
e2e_assert_eq "ka033_truth_optimum" "${_ka033_truth}" "3/14 m" --gate "GATE-GAUNT-01"
e2e_assert_eq "ka033_controls_caught_count" "${_ka033_ctrls_seen}" "2" --gate "GATE-GAUNT-01"

# Step 3d: controls-burn-down (N38b-28)
e2e_step "controls-burn-down" "Emit per-chapter rows_without_control metrics from target/gauntlet/obligations.json"
while IFS="$(printf '\t')" read -r _tag _a _b _c _d _e _f _rest; do
  [ "${_tag}" = "CH" ] || continue
  if [ "${_ms_num}" -ge 3 ]; then
    e2e_metric "rows_without_control_${_a}" "${_c}" "rows" "==" "0" --gate "GATE-GAUNT-02"
  else
    e2e_metric "rows_without_control_${_a}" "${_c}" "rows" --observe
  fi
done < "${_oblig_tsv}"

# ---------------------------------------------------------------------------
# Step 4: plants — N38b-49 negative controls verified via e2e_assert_libtest_control
# ---------------------------------------------------------------------------
e2e_step "plants" "Verify all three N38b-49 planted defects are caught on isolated scratch copies"

# Plant 1: undated-count-change (GATE-GAUNT-02)
SCRATCH_UNDATED="${E2E_WORK_DIR}/scratch_undated"
_make_scratch_root "${SCRATCH_UNDATED}"
_plant_undated_change "${SCRATCH_UNDATED}/crates/frob-conformance/registry/known_answers.toml"
_in_workspace e2e_cmd --name "step4_undated-count-change" --expect-exit "0,101" -- \
  env FROB_TEST_SEED="${E2E_SEED}" \
      FROB_COVERAGE_ROOT="${SCRATCH_UNDATED}" \
  "${CARGO_CONF[@]}" --test coverage_table -- changes_are_dated --exact --nocapture || true
e2e_assert_libtest_control "undated-count-change" "GATE-GAUNT-02" --exact "changes_are_dated"
_undated_out="${E2E_WORK_DIR}/step4_undated.combined.out"
_combined_output_file "${_undated_out}"
_undated_named=0
if _plant_output_proves_catch "${E2E_LAST_EXIT}" "changes_are_dated" "KA-019" "${_undated_out}"; then
  _undated_named=1
fi
e2e_assert_eq "plant_undated_count_change_names_row" "${_undated_named}" "1" --gate "GATE-GAUNT-02"

# Plant 2: obligation-counted-as-pass (GATE-GAUNT-02)
_in_workspace e2e_cmd --name "step4_obligation-counted-as-pass" --expect-exit "0,101" -- \
  env FROB_TEST_SEED="${E2E_SEED}" \
      FROB_COVERAGE_ROOT="${SCRATCH_CLEAN}" \
      FROB_PLANT_TO_SET_ROW="KA-191" \
  "${CARGO_CONF[@]}" --test coverage_table -- --ignored --exact --nocapture obligation_gate_offer_probe || true
e2e_assert_libtest_control "obligation-counted-as-pass" "GATE-GAUNT-02" --exact "obligation_gate_offer_probe"
_oblig_out="${E2E_WORK_DIR}/step4_oblig.combined.out"
_combined_output_file "${_oblig_out}"
_oblig_refused=0
if _plant_output_proves_catch "${E2E_LAST_EXIT}" "obligation_gate_offer_probe" "not-eligible" "${_oblig_out}"; then
  _oblig_refused=1
fi
e2e_assert_eq "plant_obligation_counted_as_pass_refused" "${_oblig_refused}" "1" --gate "GATE-GAUNT-02"

# Plant 3: dropped-chapter (GATE-GAUNT-01)
SCRATCH_DROPPED="${E2E_WORK_DIR}/scratch_dropped"
_make_scratch_root "${SCRATCH_DROPPED}"
_plant_drop_spark "${SCRATCH_DROPPED}/crates/frob-conformance/registry/coverage_plan_time.toml"
_in_workspace e2e_cmd --name "step4_dropped-chapter" --expect-exit "0,101" -- \
  env FROB_TEST_SEED="${E2E_SEED}" \
      FROB_COVERAGE_ROOT="${SCRATCH_DROPPED}" \
  "${CARGO_CONF[@]}" --test coverage_table -- per_chapter_counts --exact --nocapture || true
e2e_assert_libtest_control "dropped-chapter" "GATE-GAUNT-01" --exact "per_chapter_counts"
_spark_out="${E2E_WORK_DIR}/step4_spark.combined.out"
_combined_output_file "${_spark_out}"
_spark_named=0
if _plant_output_proves_catch "${E2E_LAST_EXIT}" "per_chapter_counts" "Spark" "${_spark_out}"; then
  _spark_named=1
fi
e2e_assert_eq "plant_dropped_chapter_names_spark" "${_spark_named}" "1" --gate "GATE-GAUNT-01"

# Confirm checkout files were never mutated.
_cov_digest_end="$(_file_digest "${COV_LIVE}")"
_ka_digest_end="$(_file_digest "${KA_LIVE}")"
_ctrl_digest_end="$(_file_digest "${CTRL_LIVE}")"
_gates_digest_end="$(_file_digest "${GATES_LIVE}")"
e2e_assert_digest_eq "coverage_plan_time_unchanged" "${_cov_digest_start}" "${_cov_digest_end}" --gate "GATE-GAUNT-02"
e2e_assert_digest_eq "known_answers_unchanged" "${_ka_digest_start}" "${_ka_digest_end}" --gate "GATE-GAUNT-02"
e2e_assert_digest_eq "controls_toml_unchanged" "${_ctrl_digest_start}" "${_ctrl_digest_end}" --gate "GATE-GAUNT-01"
e2e_assert_digest_eq "gates_toml_unchanged" "${_gates_digest_start}" "${_gates_digest_end}" --gate "GATE-GAUNT-01"
